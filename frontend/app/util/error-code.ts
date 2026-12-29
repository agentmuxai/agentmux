// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A refusal as a person reads it: srv puts a code in front (`INVALID_PROVIDER: ...`) for the programs that ask. */
export function withoutErrorCode(message: string): string {
    return message.replace(/^[A-Z][A-Z_]+: /, "");
}
