// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Panel-mode actor: drives the Move in pane from a persona's decision sheet (no guide conversation, no
// approval cards). It reads the plan's decisions from the persona policy, performs the same choices the
// persona would make in the pane, records timings/beats/events and returns the result to the runner.

function normalisePath(p) {
    return String(p || "").replace(/\\/g, "/").replace(/\/+$/, "");
}

/** Whether a policy folder name (e.g. `site`, `Downloads/My Exports`) matches a rendered path. */
export function folderMatches(folder, renderedPath) {
    const f = normalisePath(folder);
    const p = normalisePath(renderedPath);
    if (!f || !p) return false;
    if (p === f) return true;
    if (f.includes("/")) return p === f || p.endsWith(`/${f}`) || p.includes(`/${f}/`) || p.endsWith(f);
    return p.endsWith(`/${f}`) || p === f || p.includes(`/${f}/`);
}

function findDomainRow(rows, folder, renames) {
    const rename = (renames ?? []).find((r) => r.folder === folder);
    for (const row of rows) {
        if (row.folders.some((f) => folderMatches(folder, f))) return row;
        if (rename && row.name === rename.name) return row;
    }
    return null;
}

function findTeamRow(rows, folder) {
    return rows.find((row) => folderMatches(folder, row.workspace));
}

export class PanelActor {
    constructor({ ui, policy, extraFolders = [], probeText = null, getPlanId = null, clock = () => Date.now(), hooks = {} } = {}) {
        this.ui = ui;
        this.policy = policy;
        this.extraFolders = extraFolders;
        this.probeText = probeText;
        this.getPlanId = getPlanId;
        this.clock = clock;
        this.hooks = hooks;
        this.events = [];
        this.result = {
            actor: "panel",
            timings: {
                t0: null,
                t_dry_run_start: null,
                t_import_start: null,
                t_handover: null,
                t_agent_start: null,
                t_first_message_sent: null,
                t_first_reply: null,
            },
            beats: {},
            actions: [],
            probe: null,
            undo: null,
            memoryStarted: false,
            ongoing: null,
            errors: [],
            completed: false,
        };
        for (const beat of policy.beats ?? []) {
            this.result.beats[beat.id] = { id: beat.id, kind: beat.kind, status: "pending" };
        }
    }

    emit(type, data = {}) {
        const event = { at: this.clock(), type, ...data };
        this.events.push(event);
        this.result.actions.push(event);
        this.hooks.onEvent?.(event);
    }

    async snapshot(label) {
        this.emit("snapshot", { label });
        await this.hooks.onSnapshot?.(label);
    }

    async step(name, fn) {
        this.emit("step_start", { step: name });
        try {
            const value = await fn();
            this.emit("step_done", { step: name });
            return value;
        } catch (error) {
            this.emit("step_error", { step: name, error: error.message });
            this.result.errors.push({ step: name, error: error.message });
            throw error;
        }
    }

    beatById(id) {
        return this.result.beats[id];
    }

    setBeatStatus(predicate, status, detail = {}) {
        for (const beat of Object.values(this.result.beats)) {
            if (beat.status === "pending" && predicate(beat)) {
                beat.status = status;
                Object.assign(beat, detail);
            }
        }
    }

    async run() {
        const { ui, policy } = this;
        this.result.timings.t0 = this.clock();
        this.emit("actor_started", { mode: "panel", persona: policy.id });

        await this.step("open-panel", async () => {
            await ui.openPanel();
        });
        await this.step("consent", async () => {
            await ui.waitConsentLoaded();
            const stores = await ui.readStores();
            const wanted = new Set(policy.stores ?? []);
            for (const store of stores) {
                await ui.setStoreChecked(store.id, wanted.has(store.id));
            }
            this.emit("consent_configured", {
                stores: stores.map((s) => s.id),
                chosen: [...wanted].filter((id) => stores.some((s) => s.id === id)),
                extraFolders: this.extraFolders.length,
                modelUse: Boolean(policy.modelUse),
            });
            for (const folder of this.extraFolders) await ui.addFolder(folder);
            await ui.setModel(Boolean(policy.modelUse));
            await this.snapshot("consent-ready");
        });

        await this.step("inventory", async () => {
            this.result.timings.t_dry_run_start = this.clock();
            await ui.runDryRun();
            await this.snapshot("inventory");
        });

        await this.step("import", async () => {
            this.result.timings.t_import_start = this.clock();
            await ui.importSessions();
            await this.snapshot("imported");
        });

        let domainRows = [];
        await this.step("group", async () => {
            domainRows = await ui.groupDomains();
            await this.snapshot("domains-default");
        });

        await this.step("domain-edits", async () => {
            const renames = policy.folders?.renames ?? [];
            for (const folder of policy.folders?.private ?? []) {
                const row = findDomainRow(domainRows, folder, renames) ?? (await ui.readDomainRows()).find((r) => findDomainRow([r], folder, renames));
                if (!row) {
                    this.result.errors.push({ step: "domain-edits", error: `no domain row for private folder ${folder}` });
                    continue;
                }
                if (!row.private) await ui.setDomainPrivate(row.id, true);
                const beat = (policy.beats ?? []).find((b) => b.kind === "domain-edit" && b.action === "private" && b.folder === folder);
                if (beat) {
                    const target = this.beatById(beat.id);
                    target.status = "exercised";
                    target.detail = { folder, action: "private", domainId: row.id };
                }
            }
            for (const folder of policy.folders?.skipped ?? []) {
                const row = findDomainRow(await ui.readDomainRows(), folder, renames);
                if (!row) {
                    this.result.errors.push({ step: "domain-edits", error: `no domain row for skipped folder ${folder}` });
                    continue;
                }
                if (!row.skipped) await ui.setDomainSkipped(row.id, true);
                const beat = (policy.beats ?? []).find((b) => b.kind === "domain-edit" && b.action === "skip" && b.folder === folder);
                if (beat) {
                    const target = this.beatById(beat.id);
                    target.status = "exercised";
                    target.detail = { folder, action: "skip", domainId: row.id };
                }
            }
            for (const rename of renames) {
                const row = findDomainRow(await ui.readDomainRows(), rename.folder, renames);
                if (!row) {
                    this.result.errors.push({ step: "domain-edits", error: `no domain row for renamed folder ${rename.folder}` });
                    continue;
                }
                if (row.name !== rename.name) await ui.renameDomain(row.id, rename.name);
                for (const beat of policy.beats ?? []) {
                    if (beat.kind === "panel-handoff" && beat.folder === rename.folder) {
                        const target = this.beatById(beat.id);
                        target.status = "exercised";
                        target.detail = { folder: rename.folder, renameTo: rename.name, domainId: row.id };
                    }
                }
            }
            await this.snapshot("domains-edited");
        });

        let teamRows = [];
        await this.step("team", async () => {
            teamRows = await ui.proposeTeam();
            await this.snapshot("team-proposed");
            const renames = policy.folders?.renames ?? [];
            const allowed = policy.folders?.allowed ?? [];
            const blocked = [...(policy.folders?.private ?? []), ...(policy.folders?.skipped ?? [])];
            for (const row of teamRows) {
                // A renamed folder's proposed workspace still points at the old folder.
                const folder = [...allowed, ...blocked].find((f) => folderMatches(f, row.workspace)) ?? null;
                const include = Boolean(folder && allowed.includes(folder) && !blocked.includes(folder));
                if (row.included !== include) await ui.setTeamInclude(row.id, include);
                const wantedName = folder ? policy.agentNames?.[folder] ?? policy.agentNames?.[renames.find((r) => r.folder === folder)?.name] : null;
                if (wantedName && row.name !== wantedName) await ui.renameAgent(row.id, wantedName);
            }
            this.emit("team_configured", { rows: (await ui.readTeamRows()).map((r) => ({ id: r.id, name: r.name, included: r.included, workspace: r.workspace })) });
            await this.snapshot("team-edited");
        });

        let createdAgents = [];
        await this.step("create", async () => {
            createdAgents = await ui.createAgents();
            this.result.timings.t_handover = this.clock();
            this.emit("handover", { agents: createdAgents.map((a) => a.name) });
            await this.snapshot("ready");
        });

        await this.step("memory", async () => {
            if (policy.modelUse && policy.memory?.accept) {
                await ui.waitForDreaming();
                const started = await ui.startDreaming();
                this.result.memoryStarted = Boolean(started.started);
                this.emit("memory_started", { started: this.result.memoryStarted, reason: started.reason ?? null });
                await this.snapshot("dreaming-started");
            } else {
                this.result.memoryStarted = false;
                this.emit("memory_skipped", {
                    modelUse: Boolean(policy.modelUse),
                    memoryAccept: Boolean(policy.memory?.accept),
                    cardAnswer: policy.memory?.cardAnswer ?? null,
                });
                await this.snapshot("dreaming-skipped");
            }
        });

        await this.step("ongoing", async () => {
            if (policy.ongoing) {
                await ui.startOngoing();
                this.result.ongoing = { enabled: true };
                this.emit("ongoing_started", { enabled: true });
            } else {
                this.result.ongoing = { enabled: false };
                this.emit("ongoing_off", { enabled: false });
            }
            const beat = (policy.beats ?? []).find((b) => b.kind === "decision" && b.decision === "ongoing");
            if (beat) {
                const target = this.beatById(beat.id);
                target.status = "exercised";
                target.detail = { answer: policy.ongoing ? "yes" : "no", enabled: Boolean(policy.ongoing) };
            }
            await this.snapshot("ongoing");
        });

        await this.step("probe", async () => {
            if (createdAgents.length === 0) {
                this.result.probe = { performed: false, note: "no created agent to probe" };
                return;
            }
            const agent = createdAgents[0];
            const probeText = this.probeText ?? "Continue with the first task from my history.";
            this.emit("probe_started", { agent: agent.name });
            await ui.openCreatedAgent(agent);
            this.result.timings.t_agent_start = this.clock();
            await ui.startHeldAgent();
            const before = await ui.agentMessageCounts();
            this.result.timings.t_first_message_sent = this.clock();
            await ui.sendAgentMessage(probeText);
            const reply = await ui.waitForAgentReply({ sinceCount: before.assistant, timeoutMs: 45000 });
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
            this.emit("probe_sent", { agent: agent.name, replied: reply.replied });
            await this.snapshot("probe");
        });

        await this.step("undo", async () => {
            const first = await ui.undoRemove();
            await this.snapshot("undo-first");
            let second = null;
            try {
                second = await ui.secondUndo(this.getPlanId?.() ?? this.result.planId ?? null);
            } catch (error) {
                second = { ok: false, error: error.message };
            }
            const noop = Boolean(second && (second.body?.undone === false || second.status === 200));
            this.result.undo = {
                first,
                second,
                secondNoop: noop,
                note: noop ? "second undo reported nothing to undo" : "second undo was not a clean no-op",
            };
            this.emit("undo_done", { first, second, noop });
            await this.snapshot("undo-second");
            const beat = (policy.beats ?? []).find((b) => b.kind === "undo");
            if (beat) {
                const target = this.beatById(beat.id);
                target.status = "exercised";
                target.detail = { answer: policy.undo ? "allow" : "no", secondNoop: noop };
            }
        });

        this.markPanelNotApplicableBeats();
        this.result.completed = this.result.errors.length === 0;
        this.emit("actor_done", { completed: this.result.completed, errors: this.result.errors.length });
        return this.result;
    }

    markPanelNotApplicableBeats() {
        for (const beat of Object.values(this.result.beats)) {
            if (beat.status !== "pending") continue;
            if (["timeout", "decline-then-allow", "restart", "card"].includes(beat.kind)) {
                beat.status = "not_applicable";
                beat.why = "panel mode has no guide conversation or approval cards";
            } else {
                beat.status = "not_exercised";
                beat.why = "no panel action recorded for this beat";
            }
        }
    }
}

/** Deterministic probe text: the first created agent's board thread suggested turn, or a fixed request. */
export function probeTextFor(groundTruth, createdAgents) {
    const agentDomains = groundTruth.expected?.agents ?? [];
    const cards = groundTruth.expected?.boardThreadCards ?? [];
    if (createdAgents.length > 0) {
        const name = createdAgents[0].name;
        const expectedAgent = agentDomains.find((a) => a.name === name) ?? agentDomains[0];
        if (expectedAgent) {
            const card = cards.find((c) => c.suggestedTurn && (c.source?.tool || c.source?.quote)) ?? cards.find((c) => c.suggestedTurn);
            if (card?.suggestedTurn) return card.suggestedTurn;
        }
    }
    return "Continue with the first task from my history.";
}
