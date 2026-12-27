// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The turns of the demo's agents, as srv runs real ones: a message is accepted and answered, a second one waits its
 * turn, Stop ends a turn where it is, and every line goes into the agent's transcript so a pane opened later reads
 * the same thing.
 */

import type { DemoStore } from "./answer";
import { type Obj, reply, type Step, type Who } from "./mock-work";
import { AGENTS, ASKER, DEMO, questionOpen, seedAgentLines, seedNeutralAgentLines, seedRuntime, storyRunning } from "./seed";

export type Agent = (typeof AGENTS)[number];

/** How the engine reaches the page: the socket's events and its own clock. */
export type TurnIo = { emit: (event: Obj) => void; after: (ms: number, run: () => void) => void };

type Queued = { block: string; messageId: string; text: string; resend: boolean };

export type TurnState = {
    run: number;
    active: boolean;
    queue: Queued[];
    seen: Set<string>;
    /** The message being picked up, until it is in the transcript. */
    taking?: Queued;
    /** The running turn's steps that have not played yet. */
    pending?: Step[];
};

/** How long a pretend agent takes to pick a message up. */
export const ACCEPT_DELAY_MS = 150;
/** Cards a visitor's answers can add to the board before it would only be noise. */
const MAX_FILED = 4;
const ROOTS = { web: "/acme-web", product: "/acme-product", platform: "/acme-platform" } as const;

/** Said when a message waits behind the open question. */
export const ANSWER_FIRST = `${ASKER} is waiting for your answer to its question. Your message is next.`;

export function agentFor(store: DemoStore, block: string): Agent | undefined {
    const meta = store.get(`block:${block}`)?.meta as Obj | undefined;
    if (meta && meta.view !== "agent") return undefined;
    return AGENTS.find((agent) => agent.blockId === block) ?? AGENTS.find((agent) => agent.slug === meta?.agentId);
}

/** Every pane showing this agent: its own, and any second view of it. */
function blocksOf(store: DemoStore, agent: Agent): string[] {
    const blocks = store
        .list()
        .filter((obj) => obj.otype === "block" && (obj.meta as Obj | undefined)?.agentId === agent.slug)
        .map((obj) => String(obj.oid));
    return blocks.length > 0 ? blocks : [agent.blockId];
}

export function transcript(store: DemoStore, agent: Agent): string[] {
    return (store.logs[agent.slug] ??=
        agent.blockId === DEMO.agentBlock
            ? seedAgentLines(Date.now())
            : seedNeutralAgentLines(Date.now(), agent.blockId, store.story));
}

function turnOf(store: DemoStore, agent: Agent): TurnState {
    return (store.turns[agent.slug] ??= { run: 0, active: false, queue: [], seen: new Set() });
}

/** Adds lines to the agent's transcript and answers the events an open pane needs to show them. */
export function append(store: DemoStore, agent: Agent, lines: string[]): Obj[] {
    const log = transcript(store, agent);
    const before = log.length;
    log.push(...lines);
    const text = lines.map((line) => `${line}\n`).join("");
    const data64 = btoa(String.fromCharCode(...new TextEncoder().encode(text)));
    return blocksOf(store, agent).map((block) => ({
        event: "blockfile",
        scopes: [`block:${block}`],
        data: {
            zoneid: block,
            filename: "output",
            fileop: "append",
            data64,
            pos: [{ stream: `b:${block}`, gen: "demo-gen-1", line: before, lines: log.length }],
        },
    }));
}

function write(store: DemoStore, agent: Agent, lines: Obj[]): void {
    for (const event of append(store, agent, lines.map((line) => JSON.stringify(line)))) store.io.emit(event);
}

/** The asking agent is also busy while its question is open and while the work after the answer plays. */
function inStory(store: DemoStore, agent: Agent): boolean {
    return agent.slug === ASKER && (questionOpen(store.story) || storyRunning(store.story));
}

export const isBusy = (store: DemoStore, agent: Agent): boolean => turnOf(store, agent).active || inStory(store, agent);

/** What a pane's tab draws its progress bar from, as srv says it when a turn starts and ends. */
function controllerStatus(store: DemoStore, block: string, working: boolean): Obj {
    return {
        event: "controllerstatus",
        scopes: [`block:${block}`],
        data: { blockid: block, version: ++store.statusVersion, shellprocstatus: "running", shellprocexitcode: 0, is_agent_pane: true, turn_active: working },
    };
}

/** A turn started or ended: the pane tab, Fleet, the status bar and the board are told. */
export function setWorking(store: DemoStore, agent: Agent, working: boolean): void {
    const others = (store.story.busy ?? []).filter((slug) => slug !== agent.slug);
    store.story.busy = working ? [...others, agent.slug] : others;
    for (const block of blocksOf(store, agent)) store.io.emit(controllerStatus(store, block, working));
    const id = `demo-uid-${agent.slug}`;
    const row = seedRuntime(store.story).find((r) => r.agent_id === id);
    store.io.emit({ event: `agentruntime:changed:${id}`, data: row });
    store.io.emit({ event: "workqueue:changed", data: null });
}

function sayWaiting(store: DemoStore, item: Queued, ahead: number): void {
    if (!item.messageId) return;
    store.io.emit({ event: "agent-message-queued", scopes: [`block:${item.block}`], data: { message_id: item.messageId, ahead } });
}

function accept(store: DemoStore, agent: Agent, item: Queued): void {
    if (item.messageId) {
        store.io.emit({ event: "agent-message-accepted", scopes: [`block:${item.block}`], data: { message_id: item.messageId } });
    }
    // A message sent again is in the transcript already.
    if (!item.resend) {
        write(store, agent, [{ type: "user", message: { role: "user", content: item.text }, timestamp: new Date().toISOString() }]);
    }
}

function whoIs(store: DemoStore, agent: Agent, run: number): Who {
    const mates = AGENTS.filter((other) => other.tab === agent.tab && other.slug !== agent.slug);
    return {
        slug: agent.slug,
        teammate: mates.length > 0 ? mates[run % mates.length].slug : null,
        board: agent.tab === "web" && (store.story.filed?.length ?? 0) < MAX_FILED,
        root: ROOTS[agent.tab],
        turn: `demo-turn-${agent.slug}-${run}`,
        now: Date.now(),
    };
}

function fileCard(store: DemoStore, title: string): void {
    const filed = store.story.filed ?? [];
    if (filed.includes(title) || filed.length >= MAX_FILED) return;
    store.story.filed = [...filed, title];
    store.io.emit({ event: "workqueue:changed", data: null });
}

/** Plays `steps` one after another; a turn that was stopped meanwhile writes nothing more. */
function play(store: DemoStore, agent: Agent, run: number, steps: Step[], at = 0): void {
    const state = turnOf(store, agent);
    state.pending = steps.slice(at);
    if (at >= steps.length) {
        state.active = false;
        setWorking(store, agent, false);
        drain(store, agent);
        return;
    }
    store.io.after(steps[at].after, () => {
        if (state.run !== run) return;
        write(store, agent, steps[at].lines);
        if (steps[at].card) fileCard(store, steps[at].card!);
        play(store, agent, run, steps, at + 1);
    });
}

function begin(store: DemoStore, agent: Agent, item: Queued): void {
    const state = turnOf(store, agent);
    const run = ++state.run;
    state.active = true;
    state.taking = item;
    delete state.pending;
    store.io.after(ACCEPT_DELAY_MS, () => {
        if (state.run !== run) return;
        setWorking(store, agent, true);
        accept(store, agent, item);
        delete state.taking;
        play(store, agent, run, reply(store.dealer, item.text, whoIs(store, agent, run)).steps);
    });
}

/** Starts the next waiting message, if the agent is free for it. */
export function drain(store: DemoStore, agent: Agent): void {
    const state = turnOf(store, agent);
    if (isBusy(store, agent)) return;
    const next = state.queue.shift();
    if (!next) return;
    state.queue.forEach((item, ahead) => sayWaiting(store, item, ahead));
    begin(store, agent, next);
}

export type Input = {
    blockid?: unknown;
    message?: unknown;
    message_id?: unknown;
    attachments?: unknown[];
    system?: unknown;
    prestart?: unknown;
    resend?: unknown;
};

/** A message to a pane. False when the pane has no demo agent; `notice` is something to tell the visitor. */
export function input(store: DemoStore, data: Input): { handled: boolean; notice?: string } {
    const block = String(data.blockid ?? "");
    const agent = agentFor(store, block);
    if (!agent) return { handled: false };
    const text = typeof data.message === "string" ? data.message : "";
    // AgentMux's own notes and the warm-up of a session start no turn.
    if (data.prestart || data.system || (!text.trim() && !data.attachments?.length)) return { handled: true };
    const state = turnOf(store, agent);
    const messageId = typeof data.message_id === "string" ? data.message_id : "";
    const resend = Boolean(data.resend);
    if (messageId && state.seen.has(messageId) && !resend) return { handled: true };
    if (messageId) state.seen.add(messageId);
    // Sending to an agent that was shut down starts it again.
    store.story.stopped = (store.story.stopped ?? []).filter((slug) => slug !== agent.slug);
    const item: Queued = { block, messageId, text, resend };
    if (!isBusy(store, agent) && state.queue.length === 0) {
        begin(store, agent, item);
        return { handled: true };
    }
    // How many messages are ahead of this one, as srv says it.
    const ahead = state.queue.length;
    state.queue.push(item);
    store.io.after(ACCEPT_DELAY_MS, () => {
        if (state.queue.includes(item)) sayWaiting(store, item, ahead);
    });
    const asking = agent.slug === ASKER && questionOpen(store.story);
    return { handled: true, ...(asking ? { notice: ANSWER_FIRST } : {}) };
}

/**
 * After a reload the timers are gone: what each agent was still saying, and the messages waiting behind it, are written
 * at once. A message behind the open question stays queued, and in the transcript so the visitor sees it was kept.
 */
export function settle(store: DemoStore): void {
    for (const agent of AGENTS) {
        const state = store.turns[agent.slug];
        if (!state) continue;
        const waiting = state.queue.splice(0);
        if (state.taking) waiting.unshift(state.taking);
        if (state.active) {
            for (const step of state.pending ?? []) {
                write(store, agent, step.lines);
                if (step.card) fileCard(store, step.card);
            }
        }
        state.active = false;
        delete state.taking;
        delete state.pending;
        const asking = agent.slug === ASKER && questionOpen(store.story);
        for (const item of waiting) {
            accept(store, agent, item);
            if (asking) {
                state.queue.push({ ...item, resend: true });
                continue;
            }
            for (const step of reply(store.dealer, item.text, whoIs(store, agent, ++state.run)).steps) {
                write(store, agent, step.lines);
                if (step.card) fileCard(store, step.card);
            }
        }
        if (!asking) store.story.busy = (store.story.busy ?? []).filter((slug) => slug !== agent.slug);
    }
}

/** Ends a running turn where it is. True when there was one. */
export function cut(store: DemoStore, agent: Agent): boolean {
    const state = turnOf(store, agent);
    if (!state.active) return false;
    state.run++;
    state.active = false;
    // Stopped before the message was picked up: it is still part of the conversation.
    if (state.taking) accept(store, agent, state.taking);
    delete state.taking;
    delete state.pending;
    write(store, agent, [{ type: "result", subtype: "success" }]);
    setWorking(store, agent, false);
    return true;
}

/** Closes the open question without an answer; false when none is open. */
export function dismiss(store: DemoStore): boolean {
    if (!questionOpen(store.story)) return false;
    const agent = agentFor(store, DEMO.askerBlock)!;
    // Read before the flag changes, so the question is in the transcript it closes.
    transcript(store, agent);
    store.story.dismissed = true;
    write(store, agent, [
        { type: "tool_result", tool: "AskUserQuestion", id: "demo-tool-ask", status: "denied", duration: 0.1, result: "Cancelled" },
        { type: "text", content: "No answer, so I'll leave the payment stub for now." },
        { type: "result", subtype: "success" },
    ]);
    setWorking(store, agent, false);
    return true;
}

/** Ends whatever the agent is in the middle of: its question, the work after the answer, or a turn. */
function end(store: DemoStore, agent: Agent): boolean {
    if (agent.slug === ASKER && dismiss(store)) return true;
    if (agent.slug === ASKER && storyRunning(store.story)) {
        store.story.halted = true;
        write(store, agent, [{ type: "result", subtype: "success" }]);
        setWorking(store, agent, false);
        return true;
    }
    return cut(store, agent);
}

/** Stop, or Esc: the turn ends here and the next waiting message gets its go. */
export function interrupt(store: DemoStore, block: string): void {
    const agent = agentFor(store, block);
    if (!agent) return;
    // The pane shows "Stopping\u2026" until a turn ends, whoever's lines it was showing.
    if (!end(store, agent)) write(store, agent, [{ type: "result", subtype: "success" }]);
    drain(store, agent);
}

/** The process is stopped or the agent shut down: nothing waiting is run. */
export function halt(store: DemoStore, block: string): void {
    const agent = agentFor(store, block);
    if (!agent) return;
    end(store, agent);
    const state = turnOf(store, agent);
    for (const item of state.queue.splice(0)) accept(store, agent, item);
}

/** Takes a waiting message back; false when it is already being answered. */
export function withdraw(store: DemoStore, block: string, messageId: string): boolean {
    const agent = agentFor(store, block);
    if (!agent) return false;
    const state = turnOf(store, agent);
    const at = state.queue.findIndex((item) => item.messageId === messageId);
    if (at < 0) return false;
    state.queue.splice(at, 1);
    return true;
}
