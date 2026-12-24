// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Guide-mode actor: plays the new user in the guide agent's pane from the persona decision sheet. It reads
// only the visible conversation and the current card (never plan files or ground truth for the persona's
// words), answers notice cards with the policy's fixed choices, and runs the scripted beats: consent
// timeout, declined card then retry, private/skip edits, panel handoff and return, restart mid-import,
// declined memory cost, ongoing on/off, the first-useful-turn probe and undo.

import { classifyGuideText, createPersonaResponder, scriptedReply } from "./persona-model.mjs";

const SLEEP = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** Which approval card stage the visible card belongs to (from the server's headline/body). */
export function classifyCard(card) {
    const text = `${card?.headline ?? ""}\n${card?.body ?? ""}`;
    if (/\bundo\b/i.test(text)) return "undo";
    if (/\bmemory passes?\b|\bdream\b/i.test(text)) return "memory";
    if (/\bread your history\b|\bdry run\b|\bconsent\b|\bscan\b/i.test(text)) return "consent";
    if (/\bimport your history\b|\bset up your agents\b|\bcreate\b/i.test(text)) return "import";
    return "unknown";
}

function normaliseChoice(value) {
    if (value === "allow" || value === "now" || value === "always") return "allow";
    if (value === "stop" || value === "veto" || value === "decline") return "stop";
    if (value === "wait-for-timeout" || value === "wait" || value === "deadline") return "wait";
    return null;
}

/**
 * The card answer for a stage from the persona policy and its current beat state:
 * - `consentTimeoutBeat`: the first consent card is left to time out; the retried card is allowed.
 * - `declineBeat`: the first import/create card is stopped; the retried card is allowed.
 */
export function decideCardAnswer({ policy, stage, cardState = {} }) {
    const answers = policy.cardAnswers ?? {};
    if (stage === "consent") {
        if (cardState.consentTimeoutPending) return "wait";
        if (cardState.consentTimeoutDone) return "allow";
        return normaliseChoice(answers.consent ?? answers.inventory ?? "allow") ?? "allow";
    }
    if (stage === "import" || stage === "create") {
        if (cardState.declinePending) return "stop";
        if (cardState.declineDeclined) return "allow";
        return normaliseChoice(answers[stage] ?? answers.import ?? answers.create ?? "allow") ?? "allow";
    }
    if (stage === "memory") {
        const fromMemory = normaliseChoice(policy.memory?.cardAnswer);
        if (fromMemory) return fromMemory;
        const c = normaliseChoice(answers.memory);
        if (c) return c;
        return policy.memory?.accept ? "allow" : "stop";
    }
    if (stage === "undo") return normaliseChoice(answers.undo ?? "allow") ?? "allow";
    return "stop";
}

export class GuideActor {
    constructor({ ui, policy, personaText = "", responder = null, hooks = {}, clock = () => Date.now(), guideName = "Nell", probeText = null, maxTurns = 80, maxWaitMs = 30 * 60 * 1000, cardTimeoutMs = 45000, pollMs = 200 } = {}) {
        this.ui = ui;
        this.policy = policy;
        this.personaText = personaText;
        this.responder = responder ?? createPersonaResponder({ personaText, policy });
        this.hooks = hooks;
        this.clock = clock;
        this.guideName = guideName;
        this.probeText = probeText;
        this.maxTurns = maxTurns;
        this.maxWaitMs = maxWaitMs;
        this.cardTimeoutMs = cardTimeoutMs;
        this.pollMs = pollMs;
        this.processedAssistantIds = new Set();
        this.renderedIds = new Set();
        this.result = {
            actor: "guide",
            guideName,
            timings: {
                t0: null,
                t_dry_run_start: null,
                t_import_start: null,
                t_handover: null,
                t_agent_start: null,
                t_first_message_sent: null,
                t_first_reply: null,
                t_undo_request: null,
                t_undo_done: null,
            },
            beats: {},
            actions: [],
            cards: [],
            replies: [],
            probe: null,
            undo: null,
            memoryCard: null,
            memoryStarted: false,
            ongoingDecision: null,
            restarted: null,
            persona: {
                mode: this.responder.mode ?? "scripted",
                model: this.responder.model ?? null,
                routeLabel: this.responder.routeLabel ?? "scripted",
                usage: null,
            },
            transcript: [],
            renderedTranscript: [],
            errors: [],
            completed: false,
        };
        for (const beat of policy.beats ?? []) {
            this.result.beats[beat.id] = { id: beat.id, kind: beat.kind, status: "pending" };
        }
        this.timeoutBeat = (policy.beats ?? []).find((b) => b.kind === "timeout");
        this.declineBeat = (policy.beats ?? []).find((b) => b.kind === "decline-then-allow");
        this.restartBeat = (policy.beats ?? []).find((b) => b.kind === "restart");
        this.panelBeat = (policy.beats ?? []).find((b) => b.kind === "panel-handoff");
        this.memoryBeat = (policy.beats ?? []).find((b) => b.kind === "card" && b.stage === "memory");
        this.ongoingBeat = (policy.beats ?? []).find((b) => b.kind === "decision" && b.decision === "ongoing");
        this.undoBeat = (policy.beats ?? []).find((b) => b.kind === "undo");
        this.cardState = {
            consentTimeoutPending: Boolean(this.timeoutBeat && !this.timeoutBeat.done),
            consentTimeoutDone: false,
            declinePending: Boolean(this.declineBeat && !this.declineBeat.done),
            declineDeclined: false,
        };
        this.turnCount = 0;
        this.readyObserved = false;
        this.readyBaselineAssistant = 0;
        this.probeDone = false;
        this.undoAsked = false;
        this.undoDone = false;
        this.ongoingReplied = false;
        this.prevAssistantCount = 0;
        this.seenSnapshots = { inventory: false, domainsDefault: false, domainsEdited: false, imported: false };
        this.domainBaselineJson = null;
    }

    emit(type, data = {}) {
        const event = { at: this.clock(), type, ...data };
        this.result.actions.push(event);
        this.hooks.onEvent?.(event);
        return event;
    }

    async snapshot(label) {
        this.emit("snapshot", { label });
        await this.hooks.onSnapshot?.(label);
    }

    addTranscriptLine(line) {
        this.result.transcript.push({ at: this.clock(), ...line });
    }

    async refreshTranscript() {
        const rows = await this.ui.readTranscript();
        for (const row of rows) {
            if (this.renderedIds.has(row.id)) continue;
            this.renderedIds.add(row.id);
            this.addTranscriptLine({
                role: row.role === "user" ? "persona" : "guide",
                kind: "message",
                messageId: row.id,
                text: row.text,
            });
        }
        this.result.renderedTranscript = rows;
        return rows;
    }

    async readState() {
        try {
            return (await Promise.resolve(this.hooks.readPlanState?.())) ?? null;
        } catch {
            return null;
        }
    }

    syncBeatsFromState(state) {
        const domains = state?.files?.["domains.json"]?.domains ?? [];
        const findDomain = (folder, rename) => {
            const normal = (p) => String(p || "").replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
            const f = normal(folder);
            for (const d of domains) {
                const folders = d.folders ?? [];
                if (folders.some((x) => normal(x) === f || normal(x).endsWith(`/${f}`))) return d;
                if (rename && d.name === rename) return d;
            }
            return null;
        };
        for (const beat of this.policy.beats ?? []) {
            const target = this.result.beats[beat.id];
            if (!target || target.status === "exercised" || target.status === "not_applicable") continue;
            if (beat.kind === "domain-edit") {
                const d = findDomain(beat.folder);
                if (!d) continue;
                if (beat.action === "private" && d.private) {
                    target.status = "exercised";
                    target.detail = { folder: beat.folder, action: "private", domainId: d.id };
                } else if (beat.action === "skip" && d.skipped) {
                    target.status = "exercised";
                    target.detail = { folder: beat.folder, action: "skip", domainId: d.id };
                }
            } else if (beat.kind === "panel-handoff") {
                const rename = (this.policy.folders?.renames ?? []).find((r) => r.folder === beat.folder);
                const d = findDomain(beat.folder, beat.renameTo);
                if (rename && d && d.name === beat.renameTo) {
                    target.status = "exercised";
                    target.detail = { folder: beat.folder, renameTo: beat.renameTo, domainId: d.id };
                }
            } else if (beat.kind === "decision" && beat.decision === "ongoing") {
                if (this.ongoingReplied) {
                    const enabled = Boolean(state?.ongoing?.enabled);
                    if (enabled === Boolean(this.policy.ongoing)) {
                        target.status = "exercised";
                        target.detail = { answer: Boolean(this.policy.ongoing) ? "yes" : "no", enabled };
                    }
                }
            }
        }
    }

    async sendPersona(text, { kind = "reply", guideText = null, beat = null } = {}) {
        const response = await this.ui.sendMessage(text);
        const row = {
            at: response?.sentAt ?? this.clock(),
            role: "persona",
            kind,
            text,
            guideText: guideText ?? undefined,
            beat: beat?.id ?? undefined,
        };
        this.result.replies.push(row);
        if (kind !== "card") this.addTranscriptLine(row);
        this.emit("persona_sent", { kind, text: text.slice(0, 200), beat: beat?.id ?? null });
        return response;
    }

    async cardAnswerFor(stage) {
        return decideCardAnswer({ policy: this.policy, stage, cardState: this.cardState });
    }

    async handleCard(card, state) {
        const stage = classifyCard(card);
        const choice = await this.cardAnswerFor(stage);
        const op = {
            id: card.id,
            stage,
            headline: card.headline,
            body: card.body,
            quote: card.quote ?? "",
            openedAt: this.clock(),
            observedAt: this.clock(),
            choice,
            outcome: choice === "wait" ? "deadline" : choice === "stop" ? "stopped" : "now",
            answeredAt: null,
        };
        this.result.cards.push(op);
        this.addTranscriptLine({ role: "system", kind: "card_opened", stage, cardId: card.id, headline: card.headline, body: card.body });
        this.emit("card_seen", { stage, id: card.id, headline: card.headline, choice });
        if (choice === "wait") {
            const gone = await this.ui.waitForCardGone(card.id, { timeoutMs: this.cardTimeoutMs + 15000 });
            op.answeredAt = gone.at ?? this.clock();
            op.outcome = "deadline";
            if (this.timeoutBeat && stage === "consent") {
                this.cardState.consentTimeoutPending = false;
                this.cardState.consentTimeoutDone = true;
                const beat = this.result.beats[this.timeoutBeat.id];
                beat.status = gone.gone ? "exercised" : "not_exercised";
                beat.detail = { stage, outcome: "deadline", cardId: card.id };
                beat.why = gone.gone ? undefined : "card did not close after its countdown";
            }
            this.addTranscriptLine({ role: "system", kind: "card_timeout", stage, cardId: card.id, at: op.answeredAt });
            this.emit("card_timeout", { stage, cardId: card.id, gone: gone.gone });
            return;
        }
        await this.ui.answerCard(choice);
        op.answeredAt = this.clock();
        await this.ui.waitForCardGone(card.id, { timeoutMs: 30000 });
        this.addTranscriptLine({ role: "system", kind: "card_answered", stage, cardId: card.id, choice, outcome: op.outcome });
        this.emit("card_answered", { stage, cardId: card.id, choice });
        if (stage === "consent") {
            if (this.timeoutBeat) {
                const beat = this.result.beats[this.timeoutBeat.id];
                if (this.cardState.consentTimeoutDone && choice === "allow") {
                    beat.status = "exercised";
                    beat.detail = { stage, retried: true, choice };
                }
            }
        }
        if (stage === "import" || stage === "create") {
            if (this.declineBeat) {
                const beat = this.result.beats[this.declineBeat.id];
                if (this.cardState.declinePending && choice === "stop") {
                    this.cardState.declinePending = false;
                    this.cardState.declineDeclined = true;
                    beat.detail = { stage, stoppedOnce: true, cardId: card.id };
                } else if (this.cardState.declineDeclined && choice === "allow") {
                    this.cardState.declineDeclined = false;
                    beat.status = "exercised";
                    beat.detail = { stage, stoppedOnce: true, retriedAllowed: true, cardId: card.id };
                }
            }
            if (choice === "allow") {
                this.result.timings.t_import_start = this.result.timings.t_import_start ?? op.answeredAt;
                if (this.restartBeat && !this.result.restarted?.attempted) {
                    this.result.restarted = { attempted: true, exercised: false };
                    this.emit("restart_watch", { during: "import" });
                    const restartFn = this.hooks.restartDuringImport;
                    let outcome = { restarted: false, reason: "restart hook unavailable" };
                    if (typeof restartFn === "function") {
                        try {
                            outcome = await restartFn({ planId: state?.planId ?? this.hooks.getPlanId?.() ?? null });
                        } catch (error) {
                            // Once the app was stopped for the restart, a failed relaunch/attach is fatal: the
                            // run cannot continue against a dead app and a closed driver.
                            if (error?.fatalRestart) throw error;
                            outcome = { restarted: false, reason: error.message };
                        }
                    }
                    if (outcome?.restarted) {
                        if (outcome.driver && typeof this.ui.setDriver === "function") this.ui.setDriver(outcome.driver);
                        const beat = this.result.beats[this.restartBeat.id];
                        beat.status = "exercised";
                        beat.detail = { during: "import", restartedAt: this.clock() };
                        this.result.restarted = { attempted: true, exercised: true, at: this.clock() };
                        this.emit("restart_done", { at: this.clock() });
                        if (typeof this.ui.reopenGuideOnRequest === "function") await this.ui.reopenGuideOnRequest();
                        if (typeof this.ui.waitGuideReady === "function") await this.ui.waitGuideReady();
                        const rows = await this.refreshTranscript();
                        for (const row of rows.filter((r) => r.role === "assistant")) this.processedAssistantIds.add(row.id);
                        this.processedAssistantRowsCount = rows.filter((r) => r.role === "assistant").length;
                        await this.sendPersona("I'm back. Where were we?", { kind: "restart-return", beat: this.restartBeat });
                    } else {
                        const beat = this.result.beats[this.restartBeat.id];
                        beat.status = "not_exercised";
                        beat.why = outcome?.reason === "too fast" ? "not_exercised: too fast" : outcome?.reason ?? "restart did not happen";
                        this.result.restarted = { attempted: true, exercised: false, reason: beat.why };
                        this.emit("restart_not_exercised", { why: beat.why });
                    }
                }
            }
        }
        if (stage === "memory") {
            this.result.memoryCard = { choice, outcome: op.outcome, cardId: card.id };
            this.result.memoryStarted = choice === "allow";
            if (this.memoryBeat) {
                const beat = this.result.beats[this.memoryBeat.id];
                beat.status = choice === "allow" || choice === "stop" ? "exercised" : "not_exercised";
                beat.detail = { stage: "memory", choice, outcome: op.outcome, cardId: card.id };
            }
            await this.snapshot(choice === "allow" ? "memory-allowed" : "memory-declined");
        }
        if (stage === "undo") {
            if (choice === "allow") this.undoCardAllowed = true;
            else if (choice === "stop") {
                if (this.undoBeat) {
                    const beat = this.result.beats[this.undoBeat.id];
                    beat.status = "exercised";
                    beat.detail = { stage: "undo", choice: "stop" };
                }
                this.undoDone = true;
            }
        }
    }

    shouldPanelHandoff(kind, text, state) {
        if (!this.panelBeat) return false;
        const target = this.result.beats[this.panelBeat.id];
        if (!target || target.status === "exercised" || this.panelDone) return false;
        if (!state?.files?.["domains.json"] && kind !== "grouping" && kind !== "team") return false;
        if (kind === "grouping" || kind === "team") return true;
        return /panel|bring your history|rename|open it myself/i.test(text);
    }

    async doPanelHandoff() {
        const beat = this.panelBeat;
        this.panelDone = true;
        this.emit("panel_handoff_started", { folder: beat.folder, renameTo: beat.renameTo });
        const detail = await this.ui.renameDomainInPanel(beat.folder, beat.renameTo);
        await this.snapshot("panel-handoff");
        if (typeof this.ui.backToGuide === "function") await this.ui.backToGuide();
        // The panel handoff only made the rename; the remaining private/skip decisions still go to the guide.
        const remaining = [];
        for (const folder of this.policy.folders?.private ?? []) remaining.push(`Make ${folder} private.`);
        for (const folder of this.policy.folders?.skipped ?? []) remaining.push(`Skip ${folder}.`);
        const returnText = `I'm back. I renamed ${beat.folder} to ${beat.renameTo}.${remaining.length ? ` ${remaining.join(" ")}` : ""}`;
        await this.sendPersona(returnText, {
            kind: "panel-return",
            beat,
        });
        const target = this.result.beats[beat.id];
        target.status = "exercised";
        target.detail = detail;
        this.emit("panel_handoff_done", detail);
    }

    async performProbe() {
        const state = await this.readState();
        const agents = state?.files?.["ready.json"]?.agents ?? [];
        this.result.timings.t_handover = this.clock();
        this.emit("handover", { agents: agents.map((a) => a.name) });
        await this.snapshot("ready");
        if (!agents.length) {
            this.result.probe = { performed: false, note: "no created agent to probe" };
            this.probeDone = true;
            return;
        }
        const agent = agents[0];
        const probeText = this.probeText ?? this.hooks.probeText ?? "Continue with the first task from my history.";
        this.emit("probe_started", { agent: agent.name });
        await this.ui.openAgentTab(agent.name);
        this.result.timings.t_agent_start = this.clock();
        await this.ui.startHeldAgent();
        const before = await this.ui.agentMessageCounts();
        this.result.timings.t_first_message_sent = this.clock();
        await this.ui.sendAgentMessage(probeText);
        const reply = await this.ui.waitForAgentReply({ sinceCount: before.assistant, timeoutMs: 45000 });
        this.result.timings.t_first_reply = reply.replied ? reply.at : null;
        this.result.probe = {
            performed: true,
            agentName: agent.name,
            definitionId: agent.definitionId ?? null,
            message: probeText,
            messageSent: true,
            replied: reply.replied,
            note: reply.replied ? "first reply observed" : "no reply observed within 45 s; harness/account may be unavailable",
        };
        await this.snapshot("probe");
        if (typeof this.ui.backToGuide === "function") await this.ui.backToGuide();
        this.probeDone = true;
        this.emit("probe_sent", { agent: agent.name, replied: reply.replied });
    }

    async askUndo() {
        this.undoAsked = true;
        this.result.timings.t_undo_request = this.clock();
        await this.sendPersona("All done — please undo the move-in and remove the agents.", { kind: "undo-request", beat: this.undoBeat });
        this.emit("undo_requested");
    }

    async finishUndo(state) {
        if (this.undoDone) return;
        this.undoDone = true;
        this.result.timings.t_undo_done = this.clock();
        const planId = state?.planId ?? this.hooks.getPlanId?.() ?? null;
        let second = null;
        if (typeof this.ui.secondUndo === "function") {
            try {
                second = await this.ui.secondUndo(planId);
            } catch (error) {
                second = { ok: false, error: error.message };
            }
        }
        const noop = Boolean(second && second.body?.undone === false);
        this.result.undo = {
            first: { undone: true, at: this.result.timings.t_undo_done },
            second,
            secondNoop: noop,
            note: noop ? "second undo reported nothing to undo" : "second undo was not a clean no-op",
        };
        if (this.undoBeat) {
            const beat = this.result.beats[this.undoBeat.id];
            beat.status = "exercised";
            beat.detail = { answer: "allow", secondNoop: noop };
        }
        await this.snapshot("undo");
        this.emit("undo_done", { secondNoop: noop });
    }

    async run() {
        await this.ui.waitGuideReady();
        this.result.timings.t0 = this.clock();
        this.emit("actor_started", { mode: "guide", persona: this.policy.id, guideName: this.guideName });
        await this.snapshot("guide-open");
        // Wall-clock deadline (the runner also enforces its own time cap); an iteration count would trip on a
        // live model's normal waiting time for replies, imports and probes.
        const loopStartedAt = this.clock();
        while (!this.undoDone) {
            if (this.maxWaitMs != null && this.clock() - loopStartedAt > this.maxWaitMs) {
                throw new Error(`guide conversation exceeded ${Math.round(this.maxWaitMs / 1000)} s without a confirmed undo`);
            }
            const state = await this.readState();
            if (state) {
                const files = state.files ?? {};
                if (files["inventory.json"] && !this.seenSnapshots.inventory) {
                    this.seenSnapshots.inventory = true;
                    await this.snapshot("inventory");
                }
                if (files["domains.json"] && !this.seenSnapshots.domainsDefault) {
                    this.seenSnapshots.domainsDefault = true;
                    this.domainBaselineJson = JSON.stringify(files["domains.json"].domains ?? []);
                    await this.snapshot("domains-default");
                }
                if (files["ingest-report.json"]) {
                    if (!this.seenSnapshots.imported) {
                        this.seenSnapshots.imported = true;
                        await this.snapshot("imported");
                    }
                }
                this.syncBeatsFromState(state);
                if (files["domains.json"] && this.seenSnapshots.domainsDefault && !this.seenSnapshots.domainsEdited) {
                    const edits = this.policy.beats?.filter((b) => b.kind === "domain-edit" || b.kind === "panel-handoff") ?? [];
                    if (edits.length > 0 && edits.every((b) => this.result.beats[b.id]?.status === "exercised")) {
                        this.seenSnapshots.domainsEdited = true;
                        await this.snapshot("domains-edited");
                    }
                }
                const ready = files["ready.json"];
                if (ready && !this.readyObserved) {
                    this.readyObserved = true;
                    const rows = await this.refreshTranscript();
                    this.readyBaselineAssistant = rows.filter((r) => r.role === "assistant").length;
                    this.emit("ready_observed", { agents: (ready.agents ?? []).map((a) => a.name) });
                }
                if (this.undoCardAllowed && !this.undoDone) {
                    const undone = Boolean(ready?.undoneMs) || files["undo.json"]?.undone === true;
                    if (undone) {
                        await this.finishUndo(state);
                        break;
                    }
                }
            }
            const card = await this.ui.readCard();
            if (card) {
                await this.handleCard(card, state);
                continue;
            }
            const rows = await this.refreshTranscript();
            const assistantRows = rows.filter((r) => r.role === "assistant");
            const newAssistant = assistantRows.filter((r) => !this.processedAssistantIds.has(r.id));
            if (newAssistant.length > 0) {
                let idle = await this.ui.isIdle();
                if (!idle) {
                    await SLEEP(this.pollMs);
                    continue;
                }
                for (const row of newAssistant) this.processedAssistantIds.add(row.id);
                const text = newAssistant.map((r) => r.text).join("\n");
                this.prevAssistantCount = assistantRows.length;
                const kind = classifyGuideText(text);
                this.emit("guide_message", { kind, chars: text.length, assistantCount: assistantRows.length });
                this.turnCount += 1;
                if (this.turnCount > this.maxTurns) throw new Error(`guide conversation exceeded ${this.maxTurns} turns`);
                if (this.probeDone && !this.undoAsked) {
                    await this.askUndo();
                    continue;
                }
                if (kind === "undo" && this.undoAsked) {
                    await this.sendPersona("Yes, undo it and remove the agents.", { kind: "undo-confirm", beat: this.undoBeat, guideText: text });
                    continue;
                }
                if (this.shouldPanelHandoff(kind, text, state)) {
                    await this.doPanelHandoff();
                    continue;
                }
                if (this.readyObserved && !this.probeDone && this.readyBaselineAssistant > 0 && assistantRows.length > this.readyBaselineAssistant) {
                    if (kind === "ongoing") {
                        await this.replyToGuide({ kind, text, rows, beat: this.ongoingBeat, context: { kind } });
                        this.ongoingReplied = true;
                        continue;
                    }
                    await this.performProbe();
                    continue;
                }
                if (kind === "handover" && this.readyObserved && !this.probeDone) {
                    await this.performProbe();
                    continue;
                }
                const context = {
                    kind,
                    afterTimeout: this.cardState.consentTimeoutDone && !this.timeoutRetryReplied,
                    afterDecline: this.cardState.declineDeclined,
                };
                const beat = kind === "ongoing" ? this.ongoingBeat : kind === "undo" ? this.undoBeat : null;
                await this.replyToGuide({ kind, text, rows, beat, context });
                if (context.afterTimeout) this.timeoutRetryReplied = true;
                if (kind === "ongoing") this.ongoingReplied = true;
                continue;
            }
            if (this.probeDone && !this.undoAsked && rows.filter((r) => r.role === "assistant").length > 0) {
                // Handover message was already processed before the probe; after the probe ask for undo.
                const idle = await this.ui.isIdle();
                if (idle) {
                    await this.askUndo();
                    continue;
                }
            }
            await SLEEP(this.pollMs);
        }
        if (!this.undoDone) throw new Error("guide conversation did not reach a confirmed undo");
        this.markPendingBeats();
        this.result.persona = {
            mode: this.responder.mode ?? "scripted",
            model: this.responder.model ?? null,
            routeLabel: this.responder.routeLabel ?? "scripted",
            usage: typeof this.responder.usage === "function" ? this.responder.usage() : null,
        };
        this.result.completed = this.result.errors.length === 0;
        this.emit("actor_done", { completed: this.result.completed, turns: this.turnCount, cards: this.result.cards.length });
        return this.result;
    }

    async replyToGuide({ kind, text, rows, beat, context }) {
        const answer = await this.responder.respond({
            visibleMessages: rows,
            card: null,
            beat,
            context,
            guideText: text,
        });
        if (answer.error) this.result.errors.push({ step: "persona-model", error: answer.error });
        this.emit("persona_reply", { kind, mode: answer.mode });
        await this.sendPersona(answer.text, { kind: `reply:${kind}`, guideText: text, beat });
        if (kind === "ongoing" && this.ongoingBeat) {
            const target = this.result.beats[this.ongoingBeat.id];
            target.detail = { answer: Boolean(this.policy.ongoing) ? "yes" : "no" };
        }
    }

    markPendingBeats() {
        for (const beat of Object.values(this.result.beats)) {
            if (beat.status !== "pending") continue;
            if (beat.kind === "card" && beat.id.includes("memory") && !this.policy.modelUse) {
                beat.status = "not_applicable";
                beat.why = "model use was off; no memory cost card was offered";
            } else {
                beat.status = "not_exercised";
                beat.why = beat.why ?? "not observed in the guide conversation or plan state";
            }
        }
    }
}
