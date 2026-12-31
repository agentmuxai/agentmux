// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { commandRegistry } from "@/app/store/command-registry";
import type { DemoLog } from "./transport/log";
import { appWidget, ASKER, DEMO } from "./transport/seed";

export const STEPS: { phase: string; label: string; command?: string }[] = [
    { phase: "agent", label: appWidget("defwidget@agent").label, command: "open:agent" },
    { phase: "swarm", label: appWidget("defwidget@swarm").label, command: "open:swarm" },
    { phase: "kanban", label: appWidget("defwidget@kanban").label, command: "open:kanban" },
    { phase: "atlas", label: appWidget("defwidget@atlas").label, command: "open:atlas" },
    { phase: "drone", label: appWidget("defwidget@drone").label, command: "open:jobs" },
    { phase: "memory", label: appWidget("defwidget@memory").label, command: "app:memory" },
    { phase: "editor", label: appWidget("defwidget@editor").label },
    { phase: "terminal", label: appWidget("defwidget@terminal").label, command: "open:terminal" },
];

/** The report is written only when asked: `?tour=1` plays the fixed tour, `?report=1` just dumps boot. */
export function reportRequested(search: string): "tour" | "report" | null {
    const params = new URLSearchParams(search);
    if (params.get("tour") === "1") return "tour";
    if (params.get("report") === "1") return "report";
    return null;
}

/** Start the tour or the boot report for the query string; a plain load schedules neither. */
export function startFromQuery(log: DemoLog, mode: string, search: string): void {
    const request = reportRequested(search);
    if (request === "tour") scheduleTour(log, mode);
    else if (request === "report") watchBoot(log, mode);
}

/** Write the log where a headless browser's dumped DOM can be read; hidden from the page itself. */
export function publishReport(log: DemoLog, extra: Record<string, unknown>): void {
    const resources = performance.getEntriesByType("resource").map((entry) => entry.name);
    const banner = document.getElementById("agentmux-demo-banner")?.textContent ?? null;
    const report = { ...log.report(), ...extra, banner, resources };
    let node = document.getElementById("demo-spike-report");
    if (!node) {
        node = document.createElement("pre");
        node.id = "demo-spike-report";
        document.body.appendChild(node);
    }
    node.hidden = true;
    node.textContent = JSON.stringify(report);
    document.documentElement.dataset.demoSpike = "done";
}

/** Boot, then open each view that is not already in the seeded window. */
export function scheduleTour(log: DemoLog, mode: string): void {
    let finished = false;
    const publish = (extra: Record<string, unknown>) => {
        if (finished) return;
        finished = true;
        publishReport(log, extra);
    };
    // A watchdog: even when a step throws or hangs, the tour writes a report for the runner.
    setTimeout(() => {
        if (!finished) publish({ mode, tour: true, timeout: true, views: [], interactions: null, bootResources: [] });
    }, 80000);
    const start = () => {
        if (!window.api) {
            setTimeout(start, 50);
            return;
        }
        void runTour(log, mode, publish);
    };
    setTimeout(start, 0);
}

/** Dump the log once boot has failed or settled, for `?report=1`. */
export function watchBoot(log: DemoLog, mode: string): void {
    const started = Date.now();
    const timer = setInterval(() => {
        const marker = log.marker();
        if (marker === "failed" || marker === "booted" || Date.now() - started > 15000) {
            clearInterval(timer);
            setTimeout(() => publishReport(log, { mode, tour: false }), 400);
        }
    }, 200);
}

async function runTour(log: DemoLog, mode: string, publish: (extra: Record<string, unknown>) => void): Promise<void> {
    await waitFor(() => log.marker() === "booted" || log.marker() === "failed", 20000);
    const bootResources = performance.getEntriesByType("resource").map((entry) => entry.name);
    const views: { phase: string; label: string; opened: boolean; calls: number }[] = [];
    const interactions = { questionOptions: [] as string[], answered: false, cardMoved: false, error: null as string | null };
    try {
        if (log.marker() === "booted") {
            // Each window tab once, the story's last: a tab never opened keeps its panes waiting to draw.
            log.setPhase("tabs");
            for (const tab of [DEMO.productTab, DEMO.platformTab, DEMO.tab]) {
                views.push({ phase: "tabs", label: tab, opened: clickTab(tab), calls: 0 });
                await quiet(log, 800, 4000);
            }
            for (const step of STEPS) {
                log.setPhase(step.phase);
                const before = log.calls.length;
                const opened = step.command ? runCommand(step.command) : clickWidget(step.label);
                await quiet(log, 800, 4000);
                views.push({ phase: step.phase, label: step.label, opened, calls: log.calls.length - before });
                if (step.phase === "agent") {
                    log.setPhase("question");
                    // The question is on the second pane tab.
                    views.push({ phase: "question", label: ASKER, opened: clickPaneTab(ASKER), calls: 0 });
                    await quiet(log, 800, 4000);
                    try {
                        await answerQuestion(log, interactions);
                    } catch (err) {
                        interactions.error = `question: ${String((err as Error)?.message ?? err)}`;
                    }
                    await quiet(log, 800, 4000);
                }
                if (step.phase === "kanban") {
                    log.setPhase("card");
                    try {
                        await moveNamedCard(log, interactions);
                    } catch (err) {
                        interactions.error = `card: ${String((err as Error)?.message ?? err)}`;
                    }
                    await quiet(log, 800, 4000);
                }
            }
        }
    } catch (err) {
        interactions.error = String((err as Error)?.message ?? err);
    }
    publish({ mode, tour: true, views, interactions, bootResources });
}

async function answerQuestion(log: DemoLog, interactions: { questionOptions: string[]; answered: boolean; cardMoved: boolean; error: string | null }): Promise<void> {
    await waitFor(() => document.querySelectorAll(".agent-question-panel-option").length >= 3, 3000);
    const options = [...document.querySelectorAll(".agent-question-panel-option")];
    interactions.questionOptions = options.map((option) => (option.querySelector(".agent-question-panel-option-label")?.textContent ?? "").trim());
    const stripe = options.find((option) => (option.textContent ?? "").includes("Stripe"));
    const radio = stripe?.querySelector("input") as HTMLInputElement | null;
    radio?.click();
    await waitFor(() => radio?.checked === true, 1000);
    const submit = [...document.querySelectorAll(".agent-question-panel-actions button")].find((button) =>
        (button.textContent ?? "").includes("Submit answer")
    ) as HTMLButtonElement | undefined;
    if (radio?.checked && submit) submit.click();
    await waitFor(() => log.calls.some((call) => call.name === "agentanswer"), 2000);
    interactions.answered = log.calls.some((call) => call.name === "agentanswer");
}

async function moveNamedCard(log: DemoLog, interactions: { questionOptions: string[]; answered: boolean; cardMoved: boolean; error: string | null }): Promise<void> {
    const { RpcApi } = await import("@/app/store/rpc-api");
    const { TabRpcClient } = await import("@/app/store/rpc-util");
    const result = await RpcApi.KanbanActCommand(TabRpcClient, { action: "move", id: "demo-task-2", agent: "web-frontend" });
    interactions.cardMoved = result?.ok === true;
    await waitFor(() => log.calls.some((call) => call.name === "kanban.act"), 2000);
}

function runCommand(id: string): boolean {
    const known = commandRegistry.get(id) != null;
    window.dispatchEvent(new CustomEvent("agentmux-run-command", { detail: { id } }));
    return known;
}

function clickTab(id: string): boolean {
    const tab = document.querySelector<HTMLElement>(`.tab[data-tab-id="${id}"]`);
    tab?.click();
    return tab !== null;
}

function clickPaneTab(name: string): boolean {
    const label = [...document.querySelectorAll<HTMLElement>(".pane-tab-label")].find((el) => el.textContent?.trim() === name);
    label?.click();
    return label !== undefined;
}

function clickWidget(label: string): boolean {
    const find = (): Element | undefined =>
        [...document.querySelectorAll(".action-widget-slot")].find((el) => (el.textContent ?? "").includes(label));
    let slot = find();
    if (!slot) {
        const more = document.querySelector(".action-widget-more-btn");
        if (more instanceof HTMLElement) more.click();
        slot = find();
    }
    if (!(slot instanceof HTMLElement)) return false;
    // The click handler is on the Tooltip's div, around the widget icon; the slot itself has only
    // drag handlers, and a widget bar entry is not always a <button>.
    const button = slot.querySelector("button");
    const target = button ?? slot.querySelector(".widget-icon")?.parentElement ?? slot;
    target.click();
    return true;
}

function quiet(log: DemoLog, gapMs: number, maxMs: number): Promise<void> {
    return new Promise((resolve) => {
        let last = log.calls.length;
        let still = 0;
        const started = Date.now();
        const timer = setInterval(() => {
            if (log.calls.length !== last) {
                last = log.calls.length;
                still = 0;
            } else {
                still += 100;
            }
            if (still >= gapMs || Date.now() - started >= maxMs) {
                clearInterval(timer);
                resolve();
            }
        }, 100);
    });
}

function waitFor(ready: () => boolean, maxMs: number): Promise<void> {
    return new Promise((resolve) => {
        const started = Date.now();
        const timer = setInterval(() => {
            if (ready() || Date.now() - started >= maxMs) {
                clearInterval(timer);
                resolve();
            }
        }, 100);
    });
}
