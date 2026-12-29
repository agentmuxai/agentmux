// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { BrowserBookmark } from "@/types/rpc/BrowserBookmark";
import { findBookmark } from "./browser-bookmarks-logic";

function bookmark(id: string, url: string, title = "T"): BrowserBookmark {
    return { id, title, url, favicon_url: "", created_at: 0 };
}

describe("findBookmark", () => {
    it("returns undefined for an empty list", () => {
        expect(findBookmark([], "https://example.com")).toBeUndefined();
    });

    it("finds an exact URL match", () => {
        const list = [bookmark("b1", "https://example.com")];
        expect(findBookmark(list, "https://example.com")?.id).toBe("b1");
    });

    it("does not match a different URL", () => {
        const list = [bookmark("b1", "https://example.com")];
        expect(findBookmark(list, "https://example.com/other")).toBeUndefined();
    });
});
