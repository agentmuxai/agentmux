// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// srv's calls for AgentMux Packs and the shapes they answer with. Staging only reads and checks; installing, updating
// and removing are the person's answer and go through the host (`approvals.decidePack`), which agents can't call.

import type { WidgetSignatureInfo } from "@/app/store/rpc-api/widgets";
import { TabRpcClient } from "@/app/store/rpc-util";

export interface PackWidget {
    id: string;
    name: string;
    version: string;
    permissions: string[];
    /** Null or absent: it couldn't be read. */
    hasData?: boolean | null;
}

export interface PackAskWidget extends PackWidget {
    change: "added" | "updated" | "unchanged";
    addedPermissions: string[];
    droppedPermissions: string[];
    /** A widget of this id that the person installed by itself, which the pack takes over. */
    replacesInstalledWidget: boolean;
}

interface PackFacts {
    id: string;
    name: string;
    summary: string;
    version: string;
    hash: string;
    signature: WidgetSignatureInfo | null;
    /** The publisher's name is one nobody can claim by signing: say AgentMux can't tell who made it. */
    unknownMaker: boolean;
}

/** An installed pack. */
export interface PackRow extends PackFacts {
    /** The folder it was installed from. */
    source: string;
    /** The higher version that folder holds now. */
    newer: string | null;
    previous: string | null;
    state: "ok" | "broken";
    error: string | null;
    sourceProblem: "missing" | "other" | null;
    /** Whether removing can leave what its panes saved, from srv's record of the signer at install; null: not known. */
    canKeepData?: boolean | null;
    widgets: PackWidget[];
}

/** A question waiting for the person: what installing this folder would do. */
export interface PackAsk extends PackFacts {
    /** This question's own id: an answer carries it, so srv refuses an answer to a question that has changed. */
    question: string;
    change: "install" | "update" | "downgrade" | "reinstall";
    fromVersion: string | null;
    widgets: PackAskWidget[];
    removedWidgets: string[];
    /** Widgets whose earlier saved data (another maker's, kept) this install deletes. */
    deletesData: string[];
    /** The agent that staged it, or null when the person did. */
    stagedBy: string | null;
    otherFiles: string[];
    skipped: string[];
}

export interface PackList {
    packs: PackRow[];
    waiting: PackAsk[];
}

function call<T>(command: string, data: object): Promise<T> {
    return TabRpcClient.rpcCall(command, data, { timeout: 30000 }) as Promise<T>;
}

export const packsApi = {
    list: () => call<PackList>("packs.list", {}),
    /** `path`: a pack's folder, or the `pack.yaml` in it. */
    stage: (path: string) => call<{ ask: PackAsk }>("packs.stage", { path }),
    rollback: (id: string) => call<{ ask: PackAsk }>("packs.rollback", { id }),
};
