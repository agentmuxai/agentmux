// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Whether srv can say a harness is signed in: its CLI has a check command, or srv looks at what it signs in with
 *  (`signInHelp`, Gemini CLI). A harness with neither (Muse Code) is not shown as signed in by a turn that opens. */
export function hasSignInCheck(provider: { authCheckCommand?: string[]; signInHelp?: string } | undefined): boolean {
    return !!provider && ((provider.authCheckCommand?.length ?? 0) > 0 || !!provider.signInHelp);
}
