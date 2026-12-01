// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// The lab scripts' tests were written for `node --test` with `node:assert/strict`; the repo's runner is vitest. This keeps
// their `test(...)` and `assert.*` calls as they are: `test` is vitest's `it`, and each assertion is the matching `expect`.
import { expect, it } from "vitest";

export const test = it;

export const assert = {
    equal: (actual, expected, message) => expect(actual, message).toBe(expected),
    deepEqual: (actual, expected, message) => expect(actual, message).toEqual(expected),
    ok: (value, message) => expect(value, message).toBeTruthy(),
    /** `promise` rejects, and its error matches `matcher` (a RegExp or a message). */
    rejects: async (promise, matcher) => {
        await expect(promise).rejects.toThrow(matcher);
    },
};
