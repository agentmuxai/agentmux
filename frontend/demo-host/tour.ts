// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { commandRegistry } from "@/app/store/command-registry";
import type { DemoLog } from "./transport/log";

const STEPS: { phase: string; label: string; command?: string }[] = [
    { phase: "agent", label: "Agent", command: "open:agent" },
    { phase: "swarm", label: "Swarm", command: "open:swarm" },
    { phase: "kanban", label: "Kanban", command: "open:kanban" },
    { phase: "atlas", label: "Atlas", command: "open:atlas" },
    { phase: "drone", label: "Drone", command: "open:jobs" },
    { phase: "memory", label: "Memory", command: "app:memory" },
    { phase: "editor", label: "Editor" },
    { phase: "terminal", label: "Terminal", command: "open:terminal" },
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
    const start = () => {
        if (!window.api) {
            setTimeout(start, 50);
            return;
        }
        void runTour(log, mode);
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

async function runTour(log: DemoLog, mode: string): Promise<void> {
    await waitFor(() => log.marker() === "booted" || log.marker() === "failed", 20000);
    const bootResources = performance.getEntriesByType("resource").map((entry) => entry.name);
    const views: { phase: string; label: string; opened: boolean; calls: number }[] = [];
    if (log.marker() === "booted") {
        for (const step of STEPS) {
            log.setPhase(step.phase);
            const before = log.calls.length;
            const opened = step.command ? runCommand(step.command) : clickWidget(step.label);
            await quiet(log, 800, 4000);
            views.push({ phase: step.phase, label: step.label, opened, calls: log.calls.length - before });
        }
    }
    publishReport(log, { mode, tour: true, views, bootResources });
}

function runCommand(id: string): boolean {
    const known = commandRegistry.get(id) != null;
    window.dispatchEvent(new CustomEvent("agentmux-run-command", { detail: { id } }));
    return known;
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
