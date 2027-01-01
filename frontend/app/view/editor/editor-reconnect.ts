// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * After the app reconnects, what an Editor pane's open files missed: the change events sent meanwhile are gone, and a
 * srv that restarted watches nothing. Each watched file is watched again and read, and handled as a change or a removal.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

export interface ReconnectHost {
    blockId: string;
    /** The paths the pane's tabs watch. */
    watched(): string[];
    /** What the watcher would have said of `path`. */
    changed(path: string, gone: boolean): Promise<void>;
}

/** Whether a read failed because nothing is at the path (the operating system's "no such file" or "no such folder"). */
const isMissing = (e: unknown): boolean => /\(os error [23]\)/.test(e instanceof Error ? e.message : String(e));

export async function recheckWatchedFiles(host: ReconnectHost): Promise<void> {
    for (const path of new Set(host.watched())) {
        void RpcApi.WatchEditorFileCommand(TabRpcClient, { path, block_id: host.blockId }).catch(() => {});
        // Any other failure is left to the change handling: a file too large to read is still there.
        const gone = await RpcApi.ReadEditorFileCommand(TabRpcClient, { path }).then(() => false, isMissing);
        await host.changed(path, gone);
    }
}
