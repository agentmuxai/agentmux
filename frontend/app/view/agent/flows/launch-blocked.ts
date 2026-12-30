// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import * as MOS from "@/app/store/mos";

/** Block meta srv reads (`agent_state.rs`): this pane's launch is waiting for a sign-in. */
const LAUNCH_BLOCKED = "agent:launch_blocked";
const LAUNCH_BLOCKED_AT = "agent:launch_blocked_at_ms";

/**
 * Tell srv that this pane's launch stopped at "needs sign-in". The pane may have
 * no controller, or a CLI started before the check, so without this a message to
 * its agent is not held for the sign-in (with no controller it fails with "no
 * controller for block"). Best effort: the pane's own prompt does not depend on it.
 */
export async function markLaunchBlockedOnSignIn(blockId: string): Promise<void> {
    try {
        await RpcApi.SetMetaCommand(TabRpcClient, {
            oref: MOS.makeORef("block", blockId),
            meta: { [LAUNCH_BLOCKED]: "sign_in", [LAUNCH_BLOCKED_AT]: Date.now() },
        });
    } catch {
        // Best effort.
    }
}

/**
 * The pane registered its controller: it is no longer waiting for a sign-in. Writes only when the flag is set, and tries a
 * failed write once more: srv goes on reading a mark newer than the running process, so one left behind shows the agent
 * signed out and holds messages to it until a new process or a turn that succeeds, or until its account next signs in.
 */
export async function clearLaunchBlocked(blockId: string): Promise<void> {
    const oref = MOS.makeORef("block", blockId);
    if (!MOS.getMuxObjectAtom<Block>(oref)()?.meta?.[LAUNCH_BLOCKED]) return;
    const clear = () =>
        RpcApi.SetMetaCommand(TabRpcClient, { oref, meta: { [LAUNCH_BLOCKED]: null, [LAUNCH_BLOCKED_AT]: null } });
    try {
        await clear().catch(clear);
    } catch (e: unknown) {
        // The launch goes on: the registration itself succeeded.
        console.warn(`[agent] clearing the sign-in mark of block ${blockId} failed`, e);
    }
}
