// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** How long a request to start a terminal's process may go unanswered before the pane says so. */
export const TERM_START_SLOW_MS = 5000;

/** Why a terminal may be showing nothing: its start failed, or has had no answer yet. */
export type TermStartProblem = { kind: "slow" } | { kind: "failed"; message: string };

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
                this.report({ kind: "failed", message: e instanceof Error ? e.message : String(e) });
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
