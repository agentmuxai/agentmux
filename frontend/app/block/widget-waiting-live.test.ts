// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AttentionItem } from "@/app/notification/attention-list";
import { summarize, type Summary, type SummaryInput } from "@/app/statusbar/summary";

const live = vi.hoisted(() => ({ summary: (): unknown => undefined }));
vi.mock("@/app/statusbar/use-summary", () => ({ useSummary: () => () => live.summary() }));
vi.mock("./widget-waiting-open", () => ({ onlyFromAClick: vi.fn(), showWaitingPlace: vi.fn() }));

import { followWaiting } from "./widget-waiting-live";

const item = (blockId: string, over: Partial<AttentionItem> = {}): AttentionItem => ({
    blockId, name: "Builder", what: "asks a question", since: 100, kinds: [], local: true, ...over,
});
const summaryOf = (over: Partial<SummaryInput>): Summary =>
    summarize({ running: 0, items: [], apps: [], uses: [], requests: [], tasks: 0, ...over });

describe("the waiting event", () => {
    let end = () => {};
    afterEach(() => end());

    function follow(first: Partial<SummaryInput>) {
        const [summary, setSummary] = createSignal(summaryOf(first));
        live.summary = summary;
        const changed = vi.fn();
        const feed = followWaiting(changed);
        end = () => feed.dispose();
        /** How many events the next summary sends. */
        const next = (over: Partial<SummaryInput>) => {
            changed.mockClear();
            setSummary(summaryOf(over));
            return changed.mock.calls.length;
        };
        return { changed, next };
    }

    it("isn't sent for the list a widget has just read, nor for a summary made anew with the same rows", () => {
        const { changed, next } = follow({ items: [item("a")], tasks: 2 });
        expect(changed).not.toHaveBeenCalled();
        expect(next({ items: [item("a")], tasks: 2 })).toBe(0);
    });

    it("isn't sent for what a widget can't read: the words of a question, or how many agents run", () => {
        const { next } = follow({ items: [item("a")] });
        expect(next({ items: [item("a", { what: "asks another question" })] })).toBe(0);
        expect(next({ items: [item("a", { what: "asks another question" })], running: 3 })).toBe(0);
    });

    it("is sent once for a new row, a changed time, another agent, a changed count and a row that is gone", () => {
        const { next } = follow({ items: [item("a")] });
        expect(next({ items: [item("a"), item("b")] })).toBe(1);
        expect(next({ items: [item("a"), item("b", { since: 200 })] })).toBe(1);
        expect(next({ items: [item("a"), item("b", { since: 200, name: "Tester" })] })).toBe(1);
        expect(next({ items: [item("a"), item("b", { since: 200, name: "Tester" })], tasks: 1 })).toBe(1);
        expect(next({ items: [item("a"), item("b", { since: 200, name: "Tester" })], tasks: 2 })).toBe(1);
        expect(next({ items: [item("a")], tasks: 2 })).toBe(1);
    });

    it("is sent when one row takes the place of another that looks the same", () => {
        const { next } = follow({ items: [item("a")] });
        expect(next({ items: [item("b")] })).toBe(1);
    });
});
