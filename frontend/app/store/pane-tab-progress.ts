// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What an agent's pane tab pill shows about its work: a moving bar while it
 * works, a still line while it waits for the user or is signed out
 * (docs/specs/SPEC_PANE_TAB_PROGRESS_LINE_2026_10_24.md §3.2, §3.3). Out of
 * quota shows no line: a stored usage limit can outlive a move to another
 * account, so the pill could say it of an agent that can work.
 *
 * The pill derives the state from the inputs srv's `decide()` reads
 * (`controllerstatus` events and the block's meta) by the same rule, through the
 * two functions the Swarm already shares (`rankAgentStatus`, `unavailableOfMeta`).
 * It also asks the agent's runtime row (`waitsForSignIn`): a launch that stopped
 * at sign-in has run nothing and stores no failure.
 * `test/fixtures/agent-state-decide.json` holds the rows both sides are tested
 * against, so a change to `decide()` that this does not follow fails CI.
 *
 * One subscription per block that has a pill in this window, shared by every
 * consumer and closed with the last one. The value only notifies when the state
 * or its words change, not on every `controllerstatus` tick.
 */
import { MOS } from "@/app/store/global";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { BlockService } from "@/app/store/services";
import { META_AWAITING_CONFIRM, rankAgentStatus } from "@/app/store/agent-status";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { signInStateOf, waitsForSignIn } from "@/app/store/agent-sign-in";
import { unavailableOfMeta } from "@/app/store/agent-unavailable";
import type { AgentRuntimeState } from "@/types/rpc/AgentRuntimeState";
import { createMemo, createRoot, createSignal, onCleanup, type Accessor } from "solid-js";

export type PaneTabProgressState = "working" | "waiting" | "signed_out";

export interface PaneTabProgress {
    state: PaneTabProgressState;
    /** The state in the Swarm chip's words: "Working", "Waiting for you", "Signed out". */
    text: string;
}

/** What the rule reads: the controller's two turn fields, the block's meta and srv's runtime state. */
interface ProgressFacts {
    /** `is_agent_pane` of the block's controller status. False for a terminal pane. */
    isAgentPane: boolean;
    turnActive: boolean;
    meta: Record<string, unknown> | null | undefined;
    /** srv's runtime state for the pane's agent, when the row is known. */
    runtimeState?: AgentRuntimeState;
    now: number;
}

/** The META key a question sets while it waits for the user (srv's `META_AWAITING_USER`). */
const META_AWAITING_USER = "term:awaiting_user";

/** srv's `decide()`, as far as a pill shows it: working, waiting or signed out, else nothing. */
export function progressOf(facts: ProgressFacts): PaneTabProgress | null {
    const live = facts.turnActive;
    const waiting = !live && waitsForSignIn(facts.meta, facts.runtimeState);
    // A runtime row is only an agent's, so it answers for a pane with no controller yet (a launch stopped at sign-in).
    if (!facts.isAgentPane && !waiting) return null;
    const unavailable = unavailableOfMeta(facts.meta, live, facts.now);
    const status = rankAgentStatus({
        live,
        needsYou: facts.meta?.[META_AWAITING_USER] === true,
        confirmPending: facts.meta?.[META_AWAITING_CONFIRM] === true,
        unavailable: unavailable?.reason ?? (waiting ? "signed_out" : null),
    });
    if (status.kind === "needs-you") return { state: "waiting", text: "Waiting for you" };
    if (status.kind === "working") return { state: "working", text: "Working" };
    // "Signed out" is the pane's one sign-in answer (agent-sign-in.ts), so the pill and the footer tag agree.
    const signIn = signInStateOf({
        live,
        liveAuthFailure: false,
        meta: facts.meta,
        runtimeState: waiting ? "signed_out" : facts.runtimeState,
        launch: "unknown",
        now: facts.now,
    });
    if (status.kind === "unavailable" && signIn === "unauthenticated") return { state: "signed_out", text: "Signed out" };
    return null;
}

interface Entry {
    value: Accessor<PaneTabProgress | null>;
    refs: number;
    dispose: () => void;
}

const entries = new Map<string, Entry>();

function open(blockId: string): Entry {
    return createRoot((dispose) => {
        const [controller, setController] = createSignal({ isAgentPane: false, turnActive: false });
        const block = MOS.getMuxObjectAtom<Block>(`block:${blockId}`);

        // Events only fire on a state flip, so a seed that arrives after one is older than it and
        // must not replace it: the pill would stay blank for the whole turn.
        let eventLanded = false;
        void BlockService.GetControllerStatus(blockId)
            .then((rts) => {
                if (eventLanded) return;
                setController({ isAgentPane: rts?.is_agent_pane === true, turnActive: rts?.turn_active === true });
            })
            .catch(() => {
                /* no controller yet: not an agent pane */
            });
        const unsub = onMuxEvent(
            WpsEvent.ControllerStatus,
            (data) => {
                eventLanded = true;
                setController({ isAgentPane: data.is_agent_pane === true, turnActive: data.turn_active === true });
            },
            MOS.makeORef("block", blockId)
        );

        const value = createMemo<PaneTabProgress | null>(
            () =>
                progressOf({
                    ...controller(),
                    meta: block()?.meta,
                    runtimeState: sharedAgentRuntime().rowOfBlock(blockId)?.state,
                    now: Date.now(),
                }),
            null,
            { equals: (a, b) => a?.state === b?.state && a?.text === b?.text }
        );

        return {
            value,
            refs: 0,
            dispose: () => {
                unsub?.();
                dispose();
            },
        };
    });
}

/**
 * The pill's progress for `blockId`: subscribes for the life of the calling
 * component and shares the subscription with every other pill of the block.
 */
export function usePaneTabProgress(blockId: string): Accessor<PaneTabProgress | null> {
    let entry = entries.get(blockId);
    if (!entry) {
        entry = open(blockId);
        entries.set(blockId, entry);
    }
    entry.refs++;
    const held = entry;
    onCleanup(() => {
        held.refs--;
        if (held.refs > 0) return;
        if (entries.get(blockId) === held) entries.delete(blockId);
        held.dispose();
    });
    return held.value;
}

/** Blocks with an open subscription (tests). */
export function openProgressSubscriptions(): number {
    return entries.size;
}
