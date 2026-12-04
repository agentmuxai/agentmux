// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Whether the host's reported name is srv's machine (names compare case-insensitively). */
export function sameMachine(hostName: string | undefined, srvHostName: string | undefined): boolean {
    return !!hostName && !!srvHostName && hostName.toLowerCase() === srvHostName.toLowerCase();
}
