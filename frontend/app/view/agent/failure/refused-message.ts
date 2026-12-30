// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Why a message was not sent, for the failure row. srv raises its own row for the refusals its spawn
 * gate makes (sign-in, usage limit, model route, an agent running elsewhere). Every other refusal only
 * comes back as the send's error, so the pane puts this row up itself, in plain words. An error it does
 * not know stays behind the row's Details.
 */

import { CONNECTION_LOST } from "@/app/store/connection-lost";
import type { AgentFailure } from "@/types/rpc/AgentFailure";
import { t } from "@/app/i18n/i18n";
import { placeText } from "@/app/deeplinks/place-markup";

/** A failure row for a message that was not sent: its title is the whole reason. */
export type RefusedMessageFailure = AgentFailure & {
    refused: {
        /** The fix is in Settings › Advanced (Google Cloud billing), so the row offers to open it. */
        settings: boolean;
        /** The refused send was a Retry: its message is in the conversation, not in the box, so the row offers Retry. */
        retry: boolean;
        /** No answer came, so the message may have been delivered: the row ends as any other failure's does. */
        unsure: boolean;
    };
};

export function isRefusedMessage(f: AgentFailure): f is RefusedMessageFailure {
    return "refused" in f;
}

/** `failure` when it is a turn's. A row for a message that did not go is not: nothing of it is in the conversation, so it
 *  is no reason to retry, resume or sign in on a turn's behalf. A refused Retry's row is one: its message is there.
 *  `turnAttempted` is left as it is, since false marks the pane's own sign-in row (synthetic-row.ts). */
export function turnFailure<T extends { data: AgentFailure }>(failure: T | null | undefined): T | null {
    if (!failure || (failure.data && isRefusedMessage(failure.data) && !failure.data.refused.retry)) return null;
    return failure;
}

/** Whether the row says a message was not sent. Only the next send or Dismiss ends such a row. */
export function saysNotSent(f: AgentFailure): boolean {
    return isRefusedMessage(f) && !f.refused.unsure;
}

interface Explained {
    reason: string;
    settings?: boolean;
    detail?: string;
    unsure?: boolean;
}

/** srv's own sentences that are already meant for the person (agy_vertex, acp_vertex, acp, the sign-in gate). */
const PLAIN = [
    /This agent is set to use Google Cloud [\s\S]*/,
    /This agent's Vertex service account [\s\S]*/,
    /(The agent|Muse Code) couldn't open a session [\s\S]*/,
    /the agent can't take a message right now[\s\S]*/,
    /sign-in is being renewed [\s\S]*/,
];

/** What a send ends with that had no answer: its time ran out (rpc-util-base.ts), or the connection closed. */
export const NO_ANSWER = CONNECTION_LOST;

/** What srv refused, told apart by its text; the billing texts are `ReserveError` and `spend.rs`'s own. */
const KNOWN: [RegExp, (m: RegExpMatchArray) => Explained][] = [
    [
        /billing guardrails require owner confirmation[\s\S]*\(the project is ([^)]+)\)/,
        (m) => ({ reason: placeText("failureRow.refused.billingUnconfirmed", { project: m[1] }), settings: true }),
    ],
    [
        /would exceed the (\$[\d.]+) monthly cap \(used (\$[\d.]+)/,
        (m) => ({ reason: placeText("failureRow.refused.billingCap", { cap: m[1], used: m[2] }), settings: true }),
    ],
    [/Vertex spend estimate is unavailable for model ([^:]+):/, (m) => ({ reason: t("failureRow.refused.billingModel", { model: m[1] }) })],
    [/Vertex spend ledger storage is unavailable/, () => ({ reason: t("failureRow.refused.billingRecord") })],
    [/no controller for block|block \S+ not found|agentinput: load block/, () => ({ reason: t("failureRow.refused.notRunning") })],
    [/session is not open yet/, () => ({ reason: t("failureRow.refused.starting") })],
    [/a turn is running/, () => ({ reason: t("failureRow.refused.busy") })],
    [new RegExp(`EC-TIME|${CONNECTION_LOST}`), () => ({ reason: t("failureRow.refused.noAnswer"), unsure: true })],
];

function explain(error: string): Explained {
    for (const [pattern, say] of KNOWN) {
        const found = error.match(pattern);
        if (found) return say(found);
    }
    for (const pattern of PLAIN) {
        const found = error.match(pattern);
        if (found) return { reason: found[0].charAt(0).toUpperCase() + found[0].slice(1) };
    }
    return { reason: t("failureRow.refused.unknown"), detail: error };
}

/** Whether a refused message's row says by itself why `error` refused it, so no general advice is owed beside it. */
export function explainsItself(error: string): boolean {
    const { detail, unsure } = explain(error);
    return !detail && !unsure;
}

/** Whether `error` sends the person back to a failure shown earlier: a session that never opened. srv raises no row for it
 *  again, and the send itself took the earlier one down. */
export function refersToEarlierFailure(error: string): boolean {
    return error.includes("couldn't open a session (see the error above)");
}

/** The row for a send that came back with `error`. */
export function refusedMessageFailure(error: string, retry = false): RefusedMessageFailure {
    const { reason, settings = false, detail = "", unsure = false } = explain(error);
    return {
        code: "unknown_non_zero",
        title: unsure ? reason : t("failureRow.refused.title", { reason }),
        detail,
        retryable: false,
        refused: { settings, retry, unsure },
    };
}
