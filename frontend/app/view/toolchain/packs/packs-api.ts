// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// srv's calls for AgentMux Packs. Staging only reads and checks; installing, updating and removing are the person's
// answer and go through the host (`approvals.decidePack`), which agents can't call.

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { PackAsk } from "@/types/rpc/PackAsk";
import type { PackAskWidget } from "@/types/rpc/PackAskWidget";
import type { PackInfo } from "@/types/rpc/PackInfo";
import type { PackListResult } from "@/types/rpc/PackListResult";

export type { PackAsk, PackAskWidget };
/** An installed pack. */
export type PackRow = PackInfo;
export type PackList = PackListResult;

// Reading and hashing a whole pack takes longer than the usual call.
const opts = { timeout: 30000 };

export const packsApi = {
    list: () => RpcApi.PacksListCommand(TabRpcClient, opts),
    /** `path`: a pack's folder, or the `pack.yaml` in it. */
    stage: (path: string) => RpcApi.PacksStageCommand(TabRpcClient, { path }, opts),
    rollback: (id: string) => RpcApi.PacksRollbackCommand(TabRpcClient, { id }, opts),
};
