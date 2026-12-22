// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What is said while a move is out (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md §6): the person at the other
// computer decides, then the history goes, which for a very large one takes most of an hour with the agent stopped.

import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

const ASK_EVERY_MS = 5_000;

/** Where a move stands, from the `moving` part of a status answer. Anything but a sending move waits for the person there. */
function standsLine(moving: unknown, computer: string, name: string): string {
    const m = (moving ?? {}) as { stage?: unknown; percent?: unknown; waits_secs?: unknown };
    if (m.stage !== "sending" || typeof m.percent !== "number") return t("agentMove.waiting", { computer });
    const sending = t("agentMove.sending", { computer, name, percent: m.percent });
    return typeof m.waits_secs === "number" ? `${sending} ${t("agentMove.sendingWaits", { computer })}` : sending;
}

/**
 * Says at once, and then every few seconds, where the move of `agent` stands, until the returned function is called. A question that
 * gets no answer, or an answer that comes after the end, says nothing.
 */
export function watchMove(agent: string, name: string, computer: string, say: (line: string) => void): () => void {
    let over = false;
    let asking = false;
    say(standsLine(null, computer, name));
    const ask = async (): Promise<void> => {
        if (asking) return;
        asking = true;
        try {
            const r = await RpcApi.AgentMoveStatusCommand(TabRpcClient, { agent });
            if (!over && r.answer.moving) say(standsLine(r.answer.moving, computer, name));
        } catch {
            // The move goes on; the next question may be answered.
        } finally {
            asking = false;
        }
    };
    const timer = setInterval(() => void ask(), ASK_EVERY_MS);
    return () => {
        over = true;
        clearInterval(timer);
    };
}
