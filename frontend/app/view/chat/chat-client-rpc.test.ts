// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    list: vi.fn(),
    create: vi.fn(),
    read: vi.fn(),
    post: vi.fn(),
    markRead: vi.fn(),
    message: vi.fn(),
    search: vi.fn(),
    onEvent: vi.fn(),
    block: vi.fn(),
    unblock: vi.fn(),
    blocks: vi.fn(),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { ChatListCommand: h.list, ChatCreateCommand: h.create, ChatReadCommand: h.read, ChatPostCommand: h.post, ChatMarkReadCommand: h.markRead, ChatMessageCommand: h.message, ChatSearchCommand: h.search, ChatBlockCommand: h.block, ChatUnblockCommand: h.unblock, ChatBlocksCommand: h.blocks },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: h.onEvent }));

import { ChatRefusal } from "./chat-client";
import { createRpcChatClient, principalKey } from "./chat-client-rpc";

const me = { kind: "person" as const, id: "local", name: "You" };
const jory = { kind: "agent" as const, id: "jory", name: "Jory" };

function wireMessage(over: Record<string, unknown> = {}) {
    return {
        id: "01A",
        conversation: "c1",
        author: jory,
        body: "hi",
        reply_to: null,
        created: 5,
        edited: null,
        deleted: false,
        state: "delivered",
        reactions: [{ emoji: "+1", by: ["agent:jory", "person:nobody"] }],
        attachments: [],
        mentions: [],
        via: null,
        ...over,
    };
}

const wireConversation = {
    id: "c1",
    kind: "channel",
    name: "general",
    topic: "",
    unread: 2,
    mentions: 1,
    muted: false,
    last_message_at: 9,
    retention_days: 0,
    system_ref: null,
    members: [{ principal: jory, role: "owner", joined: 1 }],
};

beforeEach(() => {
    h.list.mockReset().mockResolvedValue({ me, conversations: [wireConversation] });
    h.read.mockReset();
    h.post.mockReset();
    h.markRead.mockReset().mockResolvedValue({});
    h.message.mockReset();
    h.search.mockReset();
    h.onEvent.mockReset();
});

describe("the title of a direct message", () => {
    const dm = (over: Record<string, unknown> = {}) => ({
        ...wireConversation,
        id: "d1",
        kind: "dm",
        name: "",
        members: [
            { principal: me, role: "owner", joined: 1 },
            { principal: jory, role: "member", joined: 1 },
        ],
        ...over,
    });

    it("is the other member's name, since a direct message is stored without one", async () => {
        h.list.mockResolvedValue({ me, conversations: [dm()] });
        expect((await createRpcChatClient().list())[0].name).toBe("Jory");
    });

    it("falls back to the other member's id when they have no name, and keeps a name it was given", async () => {
        h.list.mockResolvedValue({
            me,
            conversations: [
                dm({ members: [{ principal: me, role: "owner", joined: 1 }, { principal: { ...jory, name: "" }, role: "member", joined: 1 }] }),
                dm({ id: "d2", name: "Ops" }),
                { ...wireConversation, id: "c9", kind: "channel", name: "" },
            ],
        });
        const names = (await createRpcChatClient().list()).map((c) => c.name);
        expect(names).toEqual(["jory", "Ops", ""]);
    });

    it("titles a group that was given no name with the others in it, and keeps a group's own name", async () => {
        const other = { kind: "agent" as const, id: "tess", name: "Tess" };
        const members = [me, jory, other].map((principal) => ({ principal, role: "member", joined: 1 }));
        h.list.mockResolvedValue({
            me,
            conversations: [
                { ...wireConversation, id: "g1", kind: "group", name: "", members },
                { ...wireConversation, id: "g2", kind: "group", name: "Release crew", members },
            ],
        });
        expect((await createRpcChatClient().list()).map((c) => c.name)).toEqual(["Jory, Tess", "Release crew"]);
    });

    it("titles a direct message the pane has just started, from who the list said you are", async () => {
        const client = createRpcChatClient();
        await client.list();
        h.create.mockResolvedValue(dm());
        expect((await client.create({ kind: "dm", members: [jory] })).name).toBe("Jory");
    });
});

describe("the RPC chat client", () => {
    it("takes who you are from chat.list, and asks once when the pane asks for both", async () => {
        const client = createRpcChatClient();
        const [who, list] = await Promise.all([client.whoami(), client.list()]);
        expect(who).toEqual(me);
        expect(list[0]).toMatchObject({ id: "c1", unread: 2, topic: undefined, retention_days: undefined, system_ref: undefined });
        expect(h.list).toHaveBeenCalledTimes(1);
    });

    it("turns nulls into absent values and names the people of a reaction from the members it knows", async () => {
        const client = createRpcChatClient();
        await client.list();
        h.read.mockResolvedValue({ messages: [wireMessage()], has_older: false, has_newer: false });
        const [message] = await client.read({ conversation: "c1", limit: 50 });
        expect(message).toMatchObject({ reply_to: undefined, edited: undefined, via: undefined });
        expect(message.reactions[0].by).toEqual([jory, { kind: "person", id: "nobody", name: "nobody" }]);
        expect(h.read).toHaveBeenCalledWith({}, { conversation: "c1", before: null, after: null, limit: 50 });
    });

    it("posts with the pane's client id and hands the stored message back under it", async () => {
        const client = createRpcChatClient();
        h.post.mockResolvedValue(wireMessage({ id: "01B", author: me }));
        const stored = await client.post({ conversation: "c1", body: "hello", client_id: "pane-1" });
        expect(h.post).toHaveBeenCalledWith({}, expect.objectContaining({ conversation: "c1", body: "hello", client_id: "pane-1", reply_to: null }));
        expect(stored).toMatchObject({ id: "01B", client_id: "pane-1" });
    });

    it("sends the files a post names, and shows the files a stored message carries", async () => {
        const client = createRpcChatClient();
        const file = { hash: "c".repeat(64), name: "a.png", mime: "image/png", size: 10, kind: "image" };
        h.post.mockResolvedValue(wireMessage({ id: "01C", author: me, attachments: [file] }));
        const stored = await client.post({ conversation: "c1", body: "", client_id: "pane-2", attachments: [{ hash: file.hash, name: file.name }] });
        expect(h.post).toHaveBeenCalledWith({}, expect.objectContaining({ attachments: [{ hash: file.hash, name: file.name }] }));
        expect(stored.attachments).toEqual([file]);
    });

    it("says a turned-down post is a refusal, and a post that did not get through is not", async () => {
        const client = createRpcChatClient();
        h.post.mockRejectedValueOnce(new Error("this message looks like it holds a credential"));
        await expect(client.post({ conversation: "c1", body: "x", client_id: "p" })).rejects.toBeInstanceOf(ChatRefusal);
        h.post.mockRejectedValueOnce(new Error("EC-TIME: timeout waiting for response"));
        const error = await client.post({ conversation: "c1", body: "x", client_id: "p" }).catch((e) => e);
        expect(error).toBeInstanceOf(Error);
        expect(error).not.toBeInstanceOf(ChatRefusal);
    });

    it("blocks and unblocks by the principal's key, and reads who is blocked", async () => {
        const client = createRpcChatClient();
        h.blocks.mockResolvedValue({ blocked: [jory] });
        expect(await client.blocked()).toEqual([jory]);
        h.block.mockResolvedValue(undefined);
        h.unblock.mockResolvedValue(undefined);
        await client.block("agent:jory");
        await client.unblock("agent:jory");
        expect(h.block).toHaveBeenCalledWith({}, { principal: "agent:jory" });
        expect(h.unblock).toHaveBeenCalledWith({}, { principal: "agent:jory" });
        h.block.mockRejectedValueOnce(new Error("only a person has a block list"));
        await expect(client.block("agent:jory")).rejects.toBeInstanceOf(ChatRefusal);
    });

    it("searches a conversation and hands the matches back as the pane's messages", async () => {
        const client = createRpcChatClient();
        await client.list();
        h.search.mockResolvedValue({ messages: [wireMessage({ id: "01S" })], has_more: true });
        const page = await client.search({ conversation: "c1", query: "build", before: "01Z", limit: 20 });
        expect(h.search).toHaveBeenCalledWith({}, { conversation: "c1", query: "build", before: "01Z", limit: 20 });
        expect(page.has_more).toBe(true);
        expect(page.messages[0]).toMatchObject({ id: "01S", reply_to: undefined });
        await client.search({ conversation: "c1", query: "x", limit: 5 });
        expect(h.search).toHaveBeenLastCalledWith({}, { conversation: "c1", query: "x", before: null, limit: 5 });
    });

    it("marks read up to a message", async () => {
        await createRpcChatClient().markRead("c1", "01A");
        expect(h.markRead).toHaveBeenCalledWith({}, { conversation: "c1", up_to: "01A" });
    });

    it("reads the message an event names with chat.message, hands the events on in order, and returns the way to stop", async () => {
        const stop = vi.fn();
        h.onEvent.mockReturnValue(stop);
        const handler = vi.fn();
        const unsubscribe = createRpcChatClient().subscribe(handler);
        expect(h.onEvent).toHaveBeenCalledWith("chat:changed", expect.any(Function));
        const fire = h.onEvent.mock.calls[0][1];
        // The first read is slow: the second event must still come after the first.
        let finish!: () => void;
        h.message.mockImplementationOnce(() => new Promise((r) => (finish = () => r(wireMessage({ id: "01A" })))));
        fire({ conversation: "c1", message_id: "01A", conversation_changed: false, unread: 3, mentions: 0 });
        fire({ conversation: "c1", message_id: null, conversation_changed: true, unread: 0, mentions: 0 });
        await Promise.resolve();
        expect(handler).not.toHaveBeenCalled();
        finish();
        await vi.waitFor(() => expect(handler).toHaveBeenCalledTimes(2));
        expect(h.message).toHaveBeenCalledWith({}, { message_id: "01A" });
        expect(handler.mock.calls[0][0]).toMatchObject({ conversation: "c1", unread: 3, message: { id: "01A" } });
        expect(handler.mock.calls[1][0]).toMatchObject({ conversation_changed: true, message: undefined });
        expect(unsubscribe).not.toBe(stop);
        unsubscribe();
        expect(stop).toHaveBeenCalled();
    });

    it("still hands on the counts when the named message cannot be read", async () => {
        h.onEvent.mockReturnValue(vi.fn());
        const handler = vi.fn();
        createRpcChatClient().subscribe(handler);
        h.message.mockRejectedValueOnce(new Error("not a member"));
        h.onEvent.mock.calls[0][1]({ conversation: "c1", message_id: "01Z", conversation_changed: false, unread: 1, mentions: 1 });
        await vi.waitFor(() => expect(handler).toHaveBeenCalled());
        expect(handler.mock.calls[0][0]).toMatchObject({ unread: 1, mentions: 1, message: undefined });
    });

    it("keys a principal as kind:id", () => {
        expect(principalKey(jory)).toBe("agent:jory");
    });
});


describe("a reaction by a drone", () => {
    it("is named as a drone, not as a person", async () => {
        const { messageFromWire } = await import("./chat-client-rpc");
        const message = messageFromWire(wireMessage({ reactions: [{ emoji: "👍", by: ["drone:d1", "agent:jory", "person:local"] }] }) as never);
        expect(message.reactions[0].by.map((p) => p.kind)).toEqual(["drone", "agent", "person"]);
    });
});
