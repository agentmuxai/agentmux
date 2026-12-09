// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { conversation, ME } from "./chat-fake-client";
import { completeMention, mentionAt, mentionCandidates, mentionsIn } from "./chat-mentions";
import { principalKeyOf, type ChatPrincipal } from "./chat-model";

const jory: ChatPrincipal = { kind: "agent", id: "jory", name: "Jory" };
const ana: ChatPrincipal = { kind: "person", id: "p-1", name: "Ana Lima" };
const me = principalKeyOf(ME);
const group = conversation({
    id: "g",
    name: "ops",
    kind: "group",
    members: [ME, jory, ana].map((principal) => ({ principal, role: "member" as const, joined: 1 })),
});

describe("the @ the caret is at", () => {
    it("is the word after an @ that starts a word, up to the caret", () => {
        expect(mentionAt("hi @jo", 6)).toEqual({ start: 3, query: "jo" });
        expect(mentionAt("@", 1)).toEqual({ start: 0, query: "" });
        expect(mentionAt("(@an", 4)).toEqual({ start: 1, query: "an" });
        // An address, and a mention already finished, are not one.
        expect(mentionAt("mail a@example", 14)).toBeNull();
        expect(mentionAt("@jory said", 10)).toBeNull();
    });

    it("is replaced by the handle and one space", () => {
        expect(completeMention("hi @jo", 3, 6, "Jory")).toEqual({ text: "hi @Jory ", caret: 9 });
        expect(completeMention("@a ok", 0, 2, "AnaLima")).toEqual({ text: "@AnaLima ok", caret: 9 });
    });
});

describe("who can be mentioned", () => {
    it("is everyone but you by the start of their name or id, and @channel where there are people", () => {
        expect(mentionCandidates(group, me, "").map((c) => c.handle)).toEqual(["AnaLima", "Jory", "channel"]);
        expect(mentionCandidates(group, me, "jo").map((c) => c.handle)).toEqual(["Jory"]);
        expect(mentionCandidates(group, me, "p-").map((c) => c.handle)).toEqual(["AnaLima"]);
        const dm = conversation({ ...group, kind: "dm" });
        expect(mentionCandidates(dm, me, "ch")).toEqual([]);
        expect(mentionCandidates(conversation({ ...group, kind: "system" }), me, "")).toEqual([]);
    });
});

describe("a name with punctuation", () => {
    const names = ["O'Brien", 'Max "Mo" Orr', "Lee (ops)", "J.R.", "Kim-", "<bot>", "Ana, Lima!"];

    it("completes to a handle that is read back as that member", () => {
        for (const [i, name] of names.entries()) {
            const p: ChatPrincipal = { kind: "person", id: `p-${i}`, name };
            const room = conversation({ id: "r", name: "r", kind: "group", members: [ME, p].map((principal) => ({ principal, role: "member" as const, joined: 1 })) });
            const [candidate] = mentionCandidates(room, me, "");
            const written = completeMention("@", 0, 1, candidate.handle).text;
            expect(mentionsIn(`${written}hello`, room, me), name).toEqual([`person:p-${i}`]);
            // And as the last thing in a sentence.
            expect(mentionsIn(`ask @${candidate.handle}.`, room, me), name).toEqual([`person:p-${i}`]);
        }
    });
});

describe("the keys a message mentions", () => {
    const keys = (body: string) => mentionsIn(body, group, me).sort();

    it("are the members written as @name or @id, whatever the case or the punctuation after", () => {
        expect(keys("@jory, look")).toEqual(["agent:jory"]);
        expect(keys("ask @analima.")).toEqual(["person:p-1"]);
        expect(keys("**@Jory** and @p-1")).toEqual(["agent:jory", "person:p-1"]);
    });

    it("are not names inside code, addresses or people who are not there", () => {
        expect(keys("`@jory` and ```\n@jory\n``` and a@jory and @nobody")).toEqual([]);
    });

    it("for @channel are every person and no agent", () => {
        expect(keys("@channel standup")).toEqual(["person:p-1"]);
    });
});
