// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Adding or removing a bookmark must keep the bookmarks this pane doesn't know of. */

import { createRoot } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ stored: [] as { id: string; title: string; url: string }[], listFails: false, saveFails: false }));

vi.mock("@/app/store/rpc-api", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    RpcApi: {
        ListBookmarksCommand: async () => {
            if (h.listFails) throw new Error("the connection was closed");
            return { bookmarks: structuredClone(h.stored) };
        },
        // srv changes the stored list itself (bookmarks_store.rs).
        AddBookmarkCommand: async (_c: unknown, data: { url: string; title: string }) => {
            if (h.saveFails) throw new Error("parse bookmarks: expected value");
            h.stored = [...h.stored, { id: data.url, title: data.title, url: data.url }];
            return { bookmarks: structuredClone(h.stored) };
        },
        RemoveBookmarkCommand: async (_c: unknown, data: { url: string }) => {
            h.stored = h.stored.filter((b) => b.url !== data.url);
            return { bookmarks: structuredClone(h.stored) };
        },
    },
}));

import { useBookmarkList } from "./browser-bookmarks-menu";
import type { BrowserViewModel } from "./browser-model";

const pane = (url: string) =>
    createRoot(() => useBookmarkList({ urlAtom: () => url, titleAtom: () => url, faviconUrlAtom: () => "" } as unknown as BrowserViewModel));
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
const urls = () => h.stored.map((b) => b.url).sort();

describe("changing a bookmark", () => {
    beforeEach(() => {
        h.listFails = false;
        h.saveFails = false;
        h.stored = [
            { id: "1", title: "Docs", url: "https://docs.example" },
            { id: "2", title: "Mail", url: "https://mail.example" },
        ];
    });

    it("keeps the saved bookmarks when this pane could not read them", async () => {
        const list = pane("https://new.example");
        h.listFails = true;
        await list.loadBookmarks();
        h.listFails = false;
        // The menu now offers "Add bookmark" over an empty list.
        expect(list.bookmarksLoading()).toBe(false);
        list.toggleCurrentBookmark();
        await flush();
        expect(urls()).toEqual(expect.arrayContaining(["https://docs.example", "https://mail.example"]));
    });

    it("keeps a bookmark another pane added after this pane's menu was filled", async () => {
        const one = pane("https://one.example");
        const two = pane("https://two.example");
        await one.loadBookmarks();
        await two.loadBookmarks();
        one.toggleCurrentBookmark();
        await flush();
        two.toggleCurrentBookmark();
        await flush();
        expect(urls()).toEqual(["https://docs.example", "https://mail.example", "https://one.example", "https://two.example"]);
    });

    it("removes one page and keeps a bookmark another pane added since", async () => {
        const one = pane("https://docs.example");
        await one.loadBookmarks();
        h.stored.push({ id: "3", title: "News", url: "https://news.example" });
        await one.toggleCurrentBookmark();
        expect(urls()).toEqual(["https://mail.example", "https://news.example"]);
        expect(one.currentBookmark()).toBeUndefined();
    });

    it("says so when the bookmark wasn't saved, and shows none", async () => {
        const list = pane("https://new.example");
        await list.loadBookmarks();
        h.saveFails = true;
        await list.toggleCurrentBookmark();
        expect(list.bookmarksError()).toContain("parse bookmarks");
        expect(list.bookmarks()).toHaveLength(2);
        h.saveFails = false;
        await list.toggleCurrentBookmark();
        expect(list.bookmarksError()).toBeNull();
        expect(list.currentBookmark()?.url).toBe("https://new.example");
    });
});
