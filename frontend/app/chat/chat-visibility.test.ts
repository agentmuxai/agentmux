// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it } from "vitest";
import { conversationInViewAndFocused, reportChatView, resetChatViews } from "./chat-visibility";

describe("conversationInViewAndFocused", () => {
    beforeEach(resetChatViews);

    it("is true only for a conversation a visible pane shows, with the window in front", () => {
        reportChatView("p1", "dev");
        expect(conversationInViewAndFocused("dev", () => true)).toBe(true);
        expect(conversationInViewAndFocused("dev", () => false)).toBe(false);
        expect(conversationInViewAndFocused("other", () => true)).toBe(false);
    });

    it("forgets a pane that hides or closes, and follows a pane that changes conversation", () => {
        reportChatView("p1", "dev");
        reportChatView("p1", "ops");
        expect(conversationInViewAndFocused("dev", () => true)).toBe(false);
        expect(conversationInViewAndFocused("ops", () => true)).toBe(true);
        reportChatView("p1", null);
        expect(conversationInViewAndFocused("ops", () => true)).toBe(false);
    });

    it("with two panes it stays in view while either shows it", () => {
        reportChatView("p1", "dev");
        reportChatView("p2", "dev");
        reportChatView("p1", null);
        expect(conversationInViewAndFocused("dev", () => true)).toBe(true);
    });
});
