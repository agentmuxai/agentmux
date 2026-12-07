// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The People section's client over srv's people.* RPCs and the people:changed event (the generated types are in
// frontend/types/rpc). The wire's person and share are the section's own (people-model.ts), so this file only calls
// and hands back; a change of the wire is a change here.

import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { PeopleChangedEvent } from "@/types/rpc/PeopleChangedEvent";
import type { PeopleGetResult } from "@/types/rpc/PeopleGetResult";
import type { PersonView } from "@/types/rpc/PersonView";
import type { PeopleClient } from "./people-client";
import type { Person, PersonDetail } from "./people-model";

function personFromWire(wire: PersonView): Person {
    return {
        person_id: wire.person_id,
        name: wire.name,
        nickname: wire.nickname,
        sources: wire.sources,
        added_ms: wire.added_ms,
        you_share: wire.you_share,
    };
}

function detailFromWire(wire: PeopleGetResult): PersonDetail {
    return { person: personFromWire(wire.person), shares: wire.shares.map((s) => ({ ...s })), agents: wire.agents };
}

export function createRpcPeopleClient(): PeopleClient {
    return {
        async list() {
            return (await RpcApi.PeopleListCommand(TabRpcClient)).people.map(personFromWire);
        },
        async get(personId) {
            return detailFromWire(await RpcApi.PeopleGetCommand(TabRpcClient, { person_id: personId }));
        },
        async revoke(personId, kind, ref) {
            return (await RpcApi.PeopleRevokeCommand(TabRpcClient, { person_id: personId, kind, ref })).done;
        },
        async restore(personId, kind, ref) {
            return (await RpcApi.PeopleRestoreCommand(TabRpcClient, { person_id: personId, kind, ref })).done;
        },
        async rename(personId, nickname) {
            return (await RpcApi.PeopleRenameCommand(TabRpcClient, { person_id: personId, nickname })).done;
        },
        async remove(personId) {
            return (await RpcApi.PeopleRemoveCommand(TabRpcClient, { person_id: personId })).done;
        },
        async merge(fromId, intoId) {
            return (await RpcApi.PeopleMergeCommand(TabRpcClient, { from_id: fromId, into_id: intoId })).done;
        },
        async split(fromId, intoId) {
            return (await RpcApi.PeopleSplitCommand(TabRpcClient, { from_id: fromId, into_id: intoId })).done;
        },
        subscribe(handler) {
            return onMuxEvent(WpsEvent.PeopleChanged, (event: PeopleChangedEvent) => handler(event.person_id ?? undefined));
        },
    };
}
