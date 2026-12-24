// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** srv's answer to "don't start it again" for a shell that was ended: nothing is wrong. */
const ALREADY_EXITED = "controller already exited (respawn suppressed)";

/** How long a request to start a terminal's process may go unanswered before the pane says so. */
export const TERM_START_SLOW_MS = 5000;

/** Why a terminal may be showing nothing: its start failed, or has had no answer yet. */
export type TermStartProblem = { kind: "slow" } | { kind: "failed"; message: string };

/** Watches the requests to start one terminal's process. Only the newest request counts. */
export class TermStartWatch {
    private latest = 0;
    private timer: ReturnType<typeof setTimeout> | null = null;
    /** What the pane shows now. */
    problem: TermStartProblem | null = null;

    constructor(public report: (problem: TermStartProblem | null) => void = () => {}) {}

    /** A `passive` request leaves an ended shell ended, so it doesn't take over from one still waiting for its
     *  answer: that one's failure would go unheard. Answered, it does end the wait: the other's reply can be lost with
     *  the connection, and would leave the pane saying it hasn't started for good. */
    async run(request: () => Promise<unknown>, passive = false): Promise<void> {
        if (passive && this.timer != null) {
            const waiting = this.latest;
            await request();
            if (waiting === this.latest) {
                this.endWait();
                this.say(null);
            }
            return;
        }
        this.stop();
        const mine = this.latest;
        this.timer = setTimeout(() => this.say({ kind: "slow" }), TERM_START_SLOW_MS);
        try {
            await request();
        } catch (e) {
            if (mine === this.latest) {
                this.stop();
                const message = e instanceof Error ? e.message : String(e);
                // A shell left ended says nothing new, so a failure already shown stays, with its Retry.
                if (!message.includes(ALREADY_EXITED)) this.say({ kind: "failed", message });
                else if (this.problem?.kind === "slow") this.say(null);
            }
            throw e;
        }
        if (mine === this.latest) {
            this.stop();
            this.say(null);
        }
    }

    private say(problem: TermStartProblem | null): void {
        this.problem = problem;
        this.report(problem);
    }

    /** Ends the watch: an answer still to come says nothing. */
    stop(): void {
        this.latest++;
        this.endWait();
    }

    private endWait(): void {
        if (this.timer != null) clearTimeout(this.timer);
        this.timer = null;
    }
}
