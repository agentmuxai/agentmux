// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a share control (ShareFaces and the share panel) asks of srv: who your people are, who a thing is shared with, and
// the grant, revoke and restore of one share. The control knows only this interface; the app's one is the RPC below, and a
// test gives it an in-memory one. All of it is the window's own (srv refuses these commands from an agent).

import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { Person, ShareKind } from "../people-model";

/** The thing a control shares: a Kanban board (`ref` is its id), an agent's Audit, a path, the Atlas. */
export interface ShareTarget {
    kind: ShareKind;
    ref: string;
}

export interface ShareApi {
    people(): Promise<Person[]>;
    /** The person ids this thing is shared with now. */
    sharedWith(target: ShareTarget): Promise<string[]>;
    /** The refs of one kind shared with a person now (their page's rows of that kind). */
    refsSharedWith(personId: string, kind: ShareKind): Promise<string[]>;
    /** Reads only: a share made here is `read` (or `message` for an agent). */
    grant(personId: string, target: ShareTarget): Promise<void>;
    revoke(personId: string, target: ShareTarget): Promise<boolean>;
    /** Puts back a share revoked a moment ago (the Undo). */
    restore(personId: string, target: ShareTarget): Promise<boolean>;
    /** Calls back on every people:changed; returns the way to stop. */
    subscribe(handler: () => void): () => void;
}

const modeOf = (kind: ShareKind): "read" | "message" => (kind === "agent_message" ? "message" : "read");

export const rpcShareApi: ShareApi = {
    async people() {
        return (await RpcApi.PeopleListCommand(TabRpcClient)).people;
    },
    async sharedWith(target) {
        return (await RpcApi.PeopleSharedCommand(TabRpcClient, { kind: target.kind, ref: target.ref })).people;
    },
    async refsSharedWith(personId, kind) {
        return (await RpcApi.PeopleGetCommand(TabRpcClient, { person_id: personId })).shares.filter((x) => x.kind === kind).map((x) => x.ref);
    },
    async grant(personId, target) {
        await RpcApi.PeopleGrantCommand(TabRpcClient, { person_id: personId, kind: target.kind, ref: target.ref, mode: modeOf(target.kind) });
    },
    async revoke(personId, target) {
        return (await RpcApi.PeopleRevokeCommand(TabRpcClient, { person_id: personId, kind: target.kind, ref: target.ref })).done;
    },
    async restore(personId, target) {
        return (await RpcApi.PeopleRestoreCommand(TabRpcClient, { person_id: personId, kind: target.kind, ref: target.ref })).done;
    },
    subscribe(handler) {
        return onMuxEvent(WpsEvent.PeopleChanged, () => handler());
    },
};

let current: ShareApi = rpcShareApi;

export function getShareApi(): ShareApi {
    return current;
}

/** Tests only: the api in use, or the RPC one again with null. */
export function setShareApi(api: ShareApi | null): void {
    current = api ?? rpcShareApi;
}
