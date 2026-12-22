// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The "No answer yet" row: srv's watch (first_answer_watch.rs) stores it in the block's `agent:last_failure` when a prompt has
 * had no answer for two minutes, with no failure event, because the turn is still running. The pane shows it without ending
 * the turn, and takes it off when srv clears the key (an answer came, or the turn ended).
 */

import { createEffect, on, type Accessor } from "solid-js";
import { getBlockMetaKeyAtom } from "@/app/store/global";
import type { PaneFailure } from "@/app/store/agent-pane-state/types";
import type { AgentFailure } from "@/types/rpc/AgentFailure";
import { clearFailure, raiseFailure } from "./failure-writer";

/** The title srv gives the row (agents/failure.rs `no_answer_yet`), which says whose row it is. */
export const NO_ANSWER_TITLE = "No answer yet";

export function isNoAnswerRow(f: Pick<AgentFailure, "code" | "title"> | null | undefined): boolean {
    return f?.code === "no_output" && f.title === NO_ANSWER_TITLE;
}

type RowModel = Parameters<typeof raiseFailure>[0];

/** Follow the stored no-answer row: put it up when it is stored, take it down when it is cleared. */
export function watchNoAnswerRow(blockId: string, model: RowModel, failure: Accessor<PaneFailure | null>) {
    const stored = getBlockMetaKeyAtom(blockId, "agent:last_failure");
    createEffect(
        on(stored, (pf) => {
            const showing = failure();
            if (isNoAnswerRow(pf as AgentFailure | undefined)) {
                if (!isNoAnswerRow(showing?.data)) {
                    raiseFailure(model, { source: "live", failure: pf as AgentFailure, at: Date.now(), endsTurn: false });
                }
            } else if (isNoAnswerRow(showing?.data)) {
                clearFailure(model, { reason: "retracted", onlyCode: "no_output" });
            }
        }),
    );
}
