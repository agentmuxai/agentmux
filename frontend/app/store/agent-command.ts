// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// No imports: the key dispatcher loads this, and whatever it pulled in would load with it.

let agentAsked = false;

/** Runs an agent's command. A tab it makes gets its panes as before: only the person can use the start screen. */
export function asAgentsCommand<T>(run: () => T): T {
    const was = agentAsked;
    agentAsked = true;
    try {
        return run();
    } finally {
        agentAsked = was;
    }
}

/** True only while such a command runs, so ask before the first `await`. */
export const forAnAgent = (): boolean => agentAsked;
