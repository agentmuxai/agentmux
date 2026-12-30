// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether a transcript error is one a sign-in answers. The status alone does not say it: Google's coding agent refuses an
 * account that has used up its plan with a 403 ("Individual quota reached. Please upgrade your subscription"), and a button that
 * starts a sign-in under that line sends a signed-in person to a sign-in they do not need. A refusal that names a limit,
 * quota, billing or plan is the "out of quota" state (srv stores it as a usage limit), whatever its status.
 */

export const LIMIT_WORDS = /quota|usage limit|rate limit|rate-limit|billing|subscription|upgrade your|credits|exhausted|resource_exhausted|limit reached/i;

/** An error with an HTTP-like `code` and its `message`, as the transcript's error node has them. */
export function isSignInError(n: { code: number; message?: string }): boolean {
    if (n.code !== 401 && n.code !== 403) return false;
    return !LIMIT_WORDS.test(n.message ?? "");
}
