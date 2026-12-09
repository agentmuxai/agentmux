// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/agent-names", () => ({
    followAgentNames: () => {},
    agentRoster: () => [
        { id: "uid-2", slug: "pell", name: "Pell" },
        { id: "uid-1", slug: "Jory", name: "Jory" },
        { id: "uid-3", slug: "", name: "No slug" },
    ],
}));

import { setChatClient } from "./chat-client";
import { addMember, candidatesFor, createConversation, createProblem, leaveConversation, loadChatPeople, removeMember, setMuted } from "./chat-conversations";
import { conversation, createFakeChat, ME, type FakeChat } from "./chat-fake-client";
import type { ChatPerson, ChatPrincipal } from "./chat-model";
import { chatSelf, resetChatStore, retainChat } from "./chat-store";

const kit: ChatPrincipal = { kind: "person", id: "acct_kit", name: "Kit Lee" };
const bo: ChatPrincipal = { kind: "person", id: "acct_bo", name: "Bo" };
const jory: ChatPrincipal = { kind: "agent", id: "jory", name: "Jory" };

let fake: FakeChat;
let release: () => void;

beforeEach(async () => {
    fake = createFakeChat([conversation({ id: "g1", name: "ops", kind: "group", members: [{ principal: ME, role: "owner", joined: 1 }, { principal: jory, role: "member", joined: 1 }] })]);
    setChatClient(fake);
    release = retainChat();
    await vi.waitFor(() => expect(chatSelf()).not.toBeNull());
});

afterEach(() => {
    release();
    setChatClient(null);
    resetChatStore();
});

describe("candidatesFor", () => {
    it("lists the agents by their route name, then the people of paired machines, and leaves out those already in", () => {
        const people: ChatPerson[] = [
            { principal: kit, reachable: true, can_chat: true },
            { principal: bo, reachable: false, can_chat: false },
        ];
        const all = candidatesFor(people, [jory]);
        // An agent with no slug is named by its id; Jory is already in.
        expect(all.map((c) => c.principal.id)).toEqual(["uid-3", "pell", "acct_bo", "acct_kit"]);
        const remote = all.filter((c) => c.principal.kind === "person");
        expect(remote.find((c) => c.principal.id === "acct_bo")).toMatchObject({ offline: true, blocked: "no-code" });
        expect(remote.find((c) => c.principal.id === "acct_kit")).toMatchObject({ offline: false });
        expect(remote.find((c) => c.principal.id === "acct_kit")?.blocked).toBeUndefined();
    });
});

describe("createProblem", () => {
    it("asks for one for a message, two for a group and a name for a channel", () => {
        expect(createProblem("dm", "", [])).toBe("one");
        expect(createProblem("dm", "", [kit])).toBeNull();
        expect(createProblem("dm", "", [kit, bo])).toBe("one");
        expect(createProblem("group", "", [kit])).toBe("two");
        expect(createProblem("group", "", [kit, bo])).toBeNull();
        expect(createProblem("channel", "  ", [])).toBe("name");
        expect(createProblem("channel", "dev", [])).toBeNull();
    });
});

describe("the actions", () => {
    it("create a conversation and answer with it", async () => {
        const result = await createConversation({ kind: "dm", members: [kit] });
        expect(result.ok).toBe(true);
        expect(fake.conversations.some((c) => c.id === result.value?.id && c.kind === "dm")).toBe(true);
    });

    it("answer with srv's reason when it refuses, and with nothing changed", async () => {
        fake.refuseAction = "that name is taken";
        const before = fake.conversations.length;
        const result = await createConversation({ kind: "channel", name: "ops", members: [] });
        expect(result).toEqual({ ok: false, refused: "that name is taken" });
        expect(fake.conversations.length).toBe(before);
    });

    it("add, remove and mute, and leave by the signed-in person's own key", async () => {
        expect((await addMember("g1", kit)).ok).toBe(true);
        expect(fake.conversations[0].members.map((m) => m.principal.id)).toContain("acct_kit");
        expect((await removeMember("g1", kit)).ok).toBe(true);
        expect(fake.conversations[0].members.map((m) => m.principal.id)).not.toContain("acct_kit");
        expect((await setMuted("g1", true)).ok).toBe(true);
        expect(fake.conversations[0].muted).toBe(true);
        const left = await leaveConversation("g1");
        expect(left).toEqual({ ok: true, value: null });
        expect(fake.conversations.find((c) => c.id === "g1")).toBeUndefined();
    });

    it("say Chat is unavailable when no client is set", async () => {
        setChatClient(null);
        expect(await setMuted("g1", true)).toEqual({ ok: false, refused: "unavailable" });
        expect(await loadChatPeople()).toEqual([]);
    });
});
