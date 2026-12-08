// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { ChatMessage, ChatPrincipal } from "./chat-model";
import { buildTimeline, dayOf, RUN_GAP_MS } from "./chat-timeline-model";

const ann: ChatPrincipal = { kind: "person", id: "ann", name: "Ann" };
const bot: ChatPrincipal = { kind: "agent", id: "bot", name: "Bot" };
const DAY = new Date(2026, 11, 7, 10, 0, 0).getTime();

let n = 0;
const msg = (author: ChatPrincipal, created: number, extra: Partial<ChatMessage> = {}): ChatMessage => ({
    id: `01J${String(++n).padStart(6, "0")}`,
    conversation: "c",
    author,
    body: "hi",
    created,
    deleted: false,
    state: "delivered",
    reactions: [],
    ...extra,
});

describe("the timeline layout", () => {
    it("opens with the day and groups one author's close messages into one run", () => {
        const a = msg(ann, DAY);
        const b = msg(ann, DAY + 60_000);
        const items = buildTimeline([a, b], null);
        expect(items.map((i) => i.kind)).toEqual(["day", "run"]);
        expect(items[1].kind === "run" && items[1].messages).toEqual([a, b]);
    });

    it("starts a new run when the author changes or the gap is long", () => {
        const items = buildTimeline([msg(ann, DAY), msg(bot, DAY + 1000), msg(bot, DAY + 1000 + RUN_GAP_MS + 1)], null);
        expect(items.filter((i) => i.kind === "run")).toHaveLength(3);
    });

    it("tells a person from an agent of the same id", () => {
        const sameId: ChatPrincipal = { kind: "agent", id: "ann", name: "Ann the agent" };
        const items = buildTimeline([msg(ann, DAY), msg(sameId, DAY + 1000)], null);
        expect(items.filter((i) => i.kind === "run")).toHaveLength(2);
    });

    it("puts a day heading at each new day and breaks the run there", () => {
        const items = buildTimeline([msg(ann, DAY), msg(ann, DAY + 24 * 3600_000)], null);
        expect(items.map((i) => i.kind)).toEqual(["day", "run", "day", "run"]);
        expect(items[2].kind === "day" && items[2].day).toBe(dayOf(DAY + 24 * 3600_000));
    });

    it("puts the new-messages divider before the first unread one and breaks the run there", () => {
        const a = msg(ann, DAY);
        const b = msg(ann, DAY + 1000);
        const items = buildTimeline([a, b], b.id);
        expect(items.map((i) => i.kind)).toEqual(["day", "run", "unread", "run"]);
    });

    it("keys a pending message by its client id, so the stored one keeps the same row", () => {
        const pending = msg(ann, DAY, { client_id: "pane-1", state: "sending" });
        const stored = { ...pending, id: "01JSTORED", state: "delivered" as const };
        const [, before] = buildTimeline([pending], null);
        const [, after] = buildTimeline([stored], null);
        expect(before.key).toBe(after.key);
    });
});
