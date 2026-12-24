// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createSignal } from "solid-js";

/** srv's answer to "don't start it again" for a shell that was ended: nothing is wrong. */
const ALREADY_EXITED = "controller already exited (respawn suppressed)";

/** How long a request to start a terminal's process may go unanswered before the pane says so. */
export const TERM_START_SLOW_MS = 5000;

/** Why a terminal may be showing nothing: its start failed, or has had no answer yet. */
export type TermStartProblem = { kind: "slow" } | { kind: "failed"; message: string };

/**
 * The pane's start problem as a signal: set by its terminal's watch, and cleared when the process is reported running,
 * which a restart made elsewhere (the header's button) brings about without asking through the watch.
 */
export function createTermStartProblem(status: () => string) {
    const [problem, setProblem] = createSignal<TermStartProblem | null>(null);
    createEffect(() => {
        if (status() === "running") setProblem(null);
    });
    return [problem, setProblem] as const;
}

/** Watches the requests to start one terminal's process. Only the newest request counts. */
export class TermStartWatch {
    private latest = 0;
    private timer: ReturnType<typeof setTimeout> | null = null;

    constructor(public report: (problem: TermStartProblem | null) => void = () => {}) {}

    async run(request: () => Promise<unknown>): Promise<void> {
        this.stop();
        const mine = this.latest;
        this.report(null);
        this.timer = setTimeout(() => this.report({ kind: "slow" }), TERM_START_SLOW_MS);
        try {
            await request();
        } catch (e) {
            if (mine === this.latest) {
                this.stop();
                const message = e instanceof Error ? e.message : String(e);
                this.report(message.includes(ALREADY_EXITED) ? null : { kind: "failed", message });
            }
            throw e;
        }
        if (mine === this.latest) {
            this.stop();
            this.report(null);
        }
    }

    /** Ends the watch: an answer still to come says nothing. */
    stop(): void {
        this.latest++;
        if (this.timer != null) clearTimeout(this.timer);
        this.timer = null;
    }
}
