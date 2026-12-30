// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A press that stops something a countdown does anyway: a server that hangs must not leave it looking sent. */

/** How long such a press is waited for before the person is told, while there is time to press again. */
export const PRESS_ANSWER_MS = 5_000;

/** `call`, or a timeout error worded as the RPC engine's own when it has no answer in time. For a call with no limit of its own. */
export function answeredInTime<T>(call: Promise<T>): Promise<T> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const limit = new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error("EC-TIME: timeout waiting for response")), PRESS_ANSWER_MS);
    });
    return Promise.race([call, limit]).finally(() => clearTimeout(timer));
}

/** No answer yet: unlike a refusal, what was asked may still arrive. */
export const isNoAnswer = (e: unknown): boolean => String((e as Error | undefined)?.message ?? e).startsWith("EC-TIME");
