// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { ChatPresenceResult } from "@/types/rpc/ChatPresenceResult";
import type { ChatPresenceState } from "@/types/rpc/ChatPresenceState";
import type { ChatPrincipal } from "@/types/rpc/ChatPrincipal";
import { describe, expect, it } from "vitest";
import {
    ChatPresenceStore, HEARTBEAT_MS, IDLE_AWAY_MS, PresenceReporter, TYPING_SEND_GAP_MS, TypingSender, typingText,
} from "./chat-presence";

const me: ChatPrincipal = { kind: "person", id: "local", name: "You" };
const jory: ChatPrincipal = { kind: "agent", id: "jory", name: "Jory" };
const loap: ChatPrincipal = { kind: "agent", id: "loap", name: "Loap" };

const result = (members: [ChatPrincipal, ChatPresenceState][], typing: [ChatPrincipal, number][] = []): ChatPresenceResult => ({
    members: members.map(([principal, state]) => ({ principal, state })),
    typing: typing.map(([principal, ms_left]) => ({ principal, ms_left })),
});

describe("ChatPresenceStore", () => {
    it("reads each member as srv said, and offline for one it has not heard of", () => {
        const store = new ChatPresenceStore();
        store.setConversation("c", result([[jory, "working"], [me, "online"]]), 0);
        expect(store.stateOf("c", jory)).toBe("working");
        expect(store.stateOf("c", loap)).toBe("offline");
        expect(store.stateOf("other", jory)).toBe("offline");
    });

    it("is read again only for a conversation it has read", () => {
        const store = new ChatPresenceStore();
        expect(store.isKnown("c")).toBe(false);
        store.setConversation("c", result([[jory, "online"]]), 0);
        expect(store.isKnown("c")).toBe(true);
        expect(store.isKnown("other")).toBe(false);
    });

    it("shows a typing hint for as long as srv says is left, without the caller", () => {
        const store = new ChatPresenceStore();
        store.setConversation("c", result([], [[jory, 3000], [me, 3000]]), 1000);
        expect(store.typingNames("c", me, 1000 + 2999)).toEqual(["Jory"]);
        expect(store.typingNames("c", me, 1000 + 3000)).toEqual([]);
    });

    it("forgets a lapsed hint on expire, and a new answer replaces the old one", () => {
        const store = new ChatPresenceStore();
        store.setConversation("c", result([], [[jory, 2000]]), 0);
        expect(store.expire(1000)).toBe(true);
        expect(store.expire(2000)).toBe(false);
        store.setConversation("c", result([], [[jory, 4000]]), 5000);
        store.setConversation("c", result([], []), 5100); // the person posted: srv says nobody types
        expect(store.typingNames("c", me, 5200)).toEqual([]);
    });
});

describe("typingText", () => {
    it("names one, two, or counts the rest", () => {
        expect(typingText([])).toBe("");
        expect(typingText(["Jory"])).toBe("Jory is typing");
        expect(typingText(["Jory", "Loap"])).toBe("Jory and Loap are typing");
        expect(typingText(["Jory", "Loap", "Pell"])).toBe("Jory, Loap and 1 other are typing");
        expect(typingText(["a", "b", "c", "d"])).toBe("a, b and 2 others are typing");
    });
});

describe("TypingSender", () => {
    it("sends at most once every three seconds per conversation", () => {
        const sent: string[] = [];
        const sender = new TypingSender((c) => sent.push(c));
        sender.hint("a", 0);
        sender.hint("a", TYPING_SEND_GAP_MS - 1);
        sender.hint("b", 10);
        sender.hint("a", TYPING_SEND_GAP_MS);
        expect(sent).toEqual(["a", "b", "a"]);
    });

    it("sends again at once after a message was sent", () => {
        const sent: string[] = [];
        const sender = new TypingSender((c) => sent.push(c));
        sender.hint("a", 0);
        sender.sent("a");
        sender.hint("a", 100);
        expect(sent).toEqual(["a", "a"]);
    });
});

describe("PresenceReporter", () => {
    function setup() {
        const said: string[] = [];
        return { said, reporter: new PresenceReporter((s) => said.push(s), 0) };
    }

    it("says online first, then repeats it each minute while the person is here", () => {
        const { said, reporter } = setup();
        reporter.tick(0, true);
        reporter.tick(30_000, true);
        reporter.tick(HEARTBEAT_MS, true);
        expect(said).toEqual(["online", "online"]);
    });

    it("goes away after ten idle minutes, and comes back on the next input", () => {
        const { said, reporter } = setup();
        reporter.tick(0, true);
        reporter.tick(IDLE_AWAY_MS, true);
        expect(said.at(-1)).toBe("away");
        reporter.activity(IDLE_AWAY_MS + 1000);
        expect(said.at(-1)).toBe("online");
        expect(said).toEqual(["online", "away", "online"]);
    });

    it("input keeps it from going away", () => {
        const { said, reporter } = setup();
        reporter.tick(0, true);
        reporter.activity(IDLE_AWAY_MS - 1000);
        reporter.tick(IDLE_AWAY_MS, true);
        expect(said).not.toContain("away");
    });

    it("a window not in front that has been idle says nothing", () => {
        const { said, reporter } = setup();
        reporter.tick(0, true);
        said.length = 0;
        reporter.tick(IDLE_AWAY_MS + HEARTBEAT_MS, false);
        expect(said).toEqual([]);
        reporter.tick(IDLE_AWAY_MS + HEARTBEAT_MS, true);
        expect(said).toEqual(["away"]);
    });

    it("a window not in front that had input just now still reports", () => {
        const { said, reporter } = setup();
        reporter.activity(100_000);
        reporter.tick(100_000 + HEARTBEAT_MS, false);
        expect(said).toEqual(["online"]);
    });
});
