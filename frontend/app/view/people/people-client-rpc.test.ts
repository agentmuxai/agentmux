// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    list: vi.fn(),
    get: vi.fn(),
    revoke: vi.fn(),
    restore: vi.fn(),
    rename: vi.fn(),
    remove: vi.fn(),
    merge: vi.fn(),
    split: vi.fn(),
    onEvent: vi.fn(),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        PeopleListCommand: h.list,
        PeopleGetCommand: h.get,
        PeopleRevokeCommand: h.revoke,
        PeopleRestoreCommand: h.restore,
        PeopleRenameCommand: h.rename,
        PeopleRemoveCommand: h.remove,
        PeopleMergeCommand: h.merge,
        PeopleSplitCommand: h.split,
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: h.onEvent }));

import { createRpcPeopleClient } from "./people-client-rpc";

const wirePerson = { person_id: "acct:ana", name: "Ana", nickname: "", sources: ["lan", "cloud"], added_ms: 5, you_share: 2 };

describe("the People client over srv", () => {
    beforeEach(() => {
        for (const fn of Object.values(h)) fn.mockReset();
    });

    it("lists and gets people as the section has them", async () => {
        h.list.mockResolvedValue({ people: [wirePerson] });
        h.get.mockResolvedValue({
            person: wirePerson,
            shares: [{ kind: "editor_path", ref: "/work/", mode: "co-edit", granted_ms: 9, note: "" }],
            agents: ["uid-1"],
        });
        const client = createRpcPeopleClient();
        expect(await client.list()).toEqual([wirePerson]);
        const detail = await client.get("acct:ana");
        expect(h.get).toHaveBeenCalledWith({}, { person_id: "acct:ana" });
        expect(detail.person.name).toBe("Ana");
        expect(detail.shares[0]).toMatchObject({ kind: "editor_path", ref: "/work/", mode: "co-edit" });
        expect(detail.agents).toEqual(["uid-1"]);
    });

    it("sends each change with its ids and answers whether it did anything", async () => {
        h.revoke.mockResolvedValue({ done: true });
        h.restore.mockResolvedValue({ done: false });
        h.rename.mockResolvedValue({ done: true });
        h.remove.mockResolvedValue({ done: true });
        h.merge.mockResolvedValue({ done: true });
        h.split.mockResolvedValue({ done: true });
        const client = createRpcPeopleClient();
        expect(await client.revoke("acct:ana", "atlas", "*")).toBe(true);
        expect(h.revoke).toHaveBeenCalledWith({}, { person_id: "acct:ana", kind: "atlas", ref: "*" });
        expect(await client.restore("acct:ana", "atlas", "*")).toBe(false);
        expect(await client.rename("acct:ana", "Annie")).toBe(true);
        expect(h.rename).toHaveBeenCalledWith({}, { person_id: "acct:ana", nickname: "Annie" });
        expect(await client.remove("acct:ana")).toBe(true);
        expect(await client.merge("loc:a", "acct:ana")).toBe(true);
        expect(h.merge).toHaveBeenCalledWith({}, { from_id: "loc:a", into_id: "acct:ana" });
        expect(await client.split("loc:a", "acct:ana")).toBe(true);
        expect(h.split).toHaveBeenCalledWith({}, { from_id: "loc:a", into_id: "acct:ana" });
    });

    it("hands on people:changed with the person it names, or none for a reload", () => {
        const stop = vi.fn();
        h.onEvent.mockReturnValue(stop);
        const handler = vi.fn();
        const off = createRpcPeopleClient().subscribe(handler);
        expect(h.onEvent).toHaveBeenCalledWith("people:changed", expect.any(Function));
        const listener = h.onEvent.mock.calls[0][1] as (e: { person_id?: string | null }) => void;
        listener({ person_id: "acct:ana" });
        listener({});
        listener({ person_id: null });
        expect(handler.mock.calls).toEqual([["acct:ana"], [undefined], [undefined]]);
        off();
        expect(stop).toHaveBeenCalled();
    });
});
