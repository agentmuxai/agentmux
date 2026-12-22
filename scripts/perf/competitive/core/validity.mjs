// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// When a run counts. A run that fails a rule is kept in the results, marked invalid with its reasons, and repeated once;
// it is never dropped and never averaged in.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 3, 6.2.

/** The fewest memory samples a state needs (60 one-second samples are planned; a state with fewer than half is not a median). */
export const MIN_STATE_SAMPLES = 30;

/** The fewest growth blocks a growth run needs to give a slope. */
export const MIN_GROWTH_BLOCKS = 4;

const LAUNCH_KINDS = new Set(["first", "cold", "warm"]);

/**
 * The reasons `run` is not valid, from the run itself and the facts the driver observed about it:
 * `{ quiesced: boolean, withinCap: boolean, processGaps: number, agentReady: boolean, contentShown: boolean, agentReadyMarker?: boolean }` (`agentReadyMarker: false` says the product has no agent-ready detector yet, so T4 is not expected). An empty list means the run counts.
 */
export function invalidReasons(run, facts = {}) {
    const reasons = [];
    if (facts.quiesced === false) reasons.push("the host was not quiet before the run (another AgentMux or agent process, or load above the threshold)");
    if (facts.withinCap === false) reasons.push("the run went past its time cap");
    if (facts.contentShown === false && !LAUNCH_KINDS.has(run.kind)) reasons.push("the product never showed content before the memory was measured");
    if (facts.agentReady === false && !LAUNCH_KINDS.has(run.kind)) reasons.push("the agent was never ready before the run was measured");
    if (facts.processGaps > 0) reasons.push(`the process tree had ${facts.processGaps} gap(s): a process was seen without its parent`);
    const { version, versionAtEnd } = run.product;
    if (versionAtEnd && versionAtEnd !== version) reasons.push(`the product changed version during the run (${version} to ${versionAtEnd})`);
    if (LAUNCH_KINDS.has(run.kind)) {
        for (const m of ["t1Ms", "t2Ms", "t3Ms", "t4Ms"]) {
            if (m === "t4Ms" && facts.agentReadyMarker === false) continue;
            if (run.markers[m] == null) reasons.push(`marker ${m} was not reached`);
        }
        const m = run.markers;
        // The window, its content and its first echoed input come in that order; the agent can be ready at any time after the window.
        const chain = [m.t1Ms, m.t2Ms, m.t3Ms].filter((v) => v != null);
        const ordered = chain.every((v, i) => i === 0 || v >= chain[i - 1]) && (m.t4Ms == null || m.t1Ms == null || m.t4Ms >= m.t1Ms);
        if (!ordered) reasons.push("the markers are out of order");
    } else if (run.kind === "memory") {
        const states = Object.entries(run.states);
        if (states.length === 0) reasons.push("no memory state was recorded");
        for (const [name, s] of states) {
            if (s.samples.length < MIN_STATE_SAMPLES) reasons.push(`state ${name} has ${s.samples.length} samples, under ${MIN_STATE_SAMPLES}`);
        }
    } else if (run.kind === "growth") {
        const blocks = run.growth?.blocks ?? [];
        if (blocks.length < MIN_GROWTH_BLOCKS) reasons.push(`growth has ${blocks.length} blocks, under ${MIN_GROWTH_BLOCKS}`);
    }
    return reasons;
}

/** `run` with `valid` and `invalidReasons` set from `invalidReasons(run, facts)`. */
export function judgeRun(run, facts = {}) {
    const reasons = invalidReasons(run, facts);
    return { ...run, valid: reasons.length === 0, invalidReasons: reasons };
}
