// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { classifyHref } from "./link-target";

describe("classifyHref", () => {
    it("takes http(s) links as web pages", () => {
        expect(classifyHref("https://github.com/a5af")).toEqual({ kind: "web", url: "https://github.com/a5af" });
        expect(classifyHref("HTTP://example.com")).toEqual({ kind: "web", url: "HTTP://example.com" });
    });

    it("takes absolute paths as local files", () => {
        expect(classifyHref("C:/Users/me/notes.md")).toEqual({ kind: "file", path: "C:/Users/me/notes.md" });
        expect(classifyHref(String.raw`C:\Users\me\notes.md`)).toEqual({ kind: "file", path: String.raw`C:\Users\me\notes.md` });
        // The markdown pipeline percent-encodes a backslash.
        expect(classifyHref("C:%5CUsers%5Cme%5Cnotes.md")).toEqual({ kind: "file", path: String.raw`C:\Users\me\notes.md` });
        expect(classifyHref("/home/me/notes.md")).toEqual({ kind: "file", path: "/home/me/notes.md" });
        expect(classifyHref("~/notes.md")).toEqual({ kind: "file", path: "~/notes.md" });
        expect(classifyHref("~")).toEqual({ kind: "file", path: "~" });
        expect(classifyHref("/home/me/a%20b.md")).toEqual({ kind: "file", path: "/home/me/a b.md" });
    });

    it("takes file: URLs as local files, drive letters and spaces included", () => {
        expect(classifyHref("file:///C:/Users/me/a%20b.md")).toEqual({ kind: "file", path: "C:/Users/me/a b.md" });
        expect(classifyHref("file:///home/me/notes.md")).toEqual({ kind: "file", path: "/home/me/notes.md" });
        expect(classifyHref("file://localhost/home/me/notes.md")).toEqual({ kind: "file", path: "/home/me/notes.md" });
        expect(classifyHref("file:///home/me/notes.md#section")).toEqual({ kind: "file", path: "/home/me/notes.md" });
        expect(classifyHref("file:")).toEqual({ kind: "blocked" });
    });

    it("opens no path on another computer, however the link writes it", () => {
        for (const href of [
            "file://server/share/x.md",
            "file:////server/share/x.md",
            "file://localhost//server/share/x.md",
            "file:///%5C%5Cserver%5Cshare%5Cx.md",
            "file:///%2F%2Fserver/share/x.md",
            String.raw`\\server\share\x.md`,
            String.raw`\\?\UNC\server\share\x.md`,
            "%5C%5Cserver%5Cshare%5Cx.md",
            String.raw`/\server\share\x.md`,
            "/%5Cserver/share/x.md",
            "/%2Fserver/share/x.md",
            "/??/UNC/server/share/x.md",
            "agentmux://file?path=%5C%5Cserver%5Cshare%5Cx.md",
            "agentmux://file?path=%2F%2Fserver%2Fshare%2Fx.md",
            "agentmux://file?path=%2F%5Cserver%5Cshare%5Cx.md",
            "agentmux://file?path=%20%5C%5Cserver%5Cshare",
        ]) {
            expect(classifyHref(href), href).toEqual({ kind: "blocked" });
        }
    });

    it("takes agentmux://task/<n> as a task, and no other agentmux: URL as anything to open", () => {
        expect(classifyHref("agentmux://task/14995")).toEqual({ kind: "task", num: 14995 });
        expect(classifyHref("agentmux://task/12/")).toEqual({ kind: "task", num: 12 });
        for (const href of [
            "agentmux://task/",
            "agentmux://task/12/close",
            "agentmux://task/12?do=cancel",
            "agentmux://task/abc",
            "agentmux://agents/x/stop",
            "agentmux:task/12",
        ]) {
            expect(classifyHref(href)).toEqual({ kind: "blocked" });
        }
    });

    it("reads the board a task link names", () => {
        expect(classifyHref("agentmux://kanban/board/wish/task/45")).toEqual({ kind: "task", num: 45, board: "wish" });
        expect(classifyHref("agentmux://kanban/board/Client-X/task/45")).toEqual({ kind: "task", num: 45, board: "client-x" });
        // A query on a task address is not one the deep link parser takes, so it is not one here either.
        for (const href of ["agentmux://task/45?board=wish", "agentmux://kanban/board/wish/task/45?do=cancel"]) {
            expect(classifyHref(href)).toEqual({ kind: "blocked" });
        }
    });

    it("reads any other agentmux: URL that is a place in AgentMux as a place, and blocks one that isn't", () => {
        const place = classifyHref("agentmux://settings/recording#recording.engine");
        expect(place.kind).toBe("place");
        expect(place.kind === "place" && place.link.canonical).toBe("agentmux://settings/recording#recording.engine");
        for (const href of ["agentmux://nowhere", "agentmux://settings/recording?connection=wsl", "agentmux://vault/entry/My%20SSN"]) {
            expect(classifyHref(href)).toEqual({ kind: "blocked" });
        }
    });

    it("reads agentmux://file?path=<path> as a file a message names, and blocks every other form of it", () => {
        expect(classifyHref("agentmux://file?path=docs%2Fa%20b.md")).toEqual({ kind: "entityfile", path: "docs/a b.md" });
        for (const href of ["agentmux://file", "agentmux://file?path=", "agentmux://file/docs/a.md", "agentmux://file?path=a.md&x=1", "agentmux://file?path=a b"]) {
            expect(classifyHref(href)).toEqual({ kind: "blocked" });
        }
    });

    it("reads an agent link, and blocks every other form of it", () => {
        expect(classifyHref("agentmux://agent/opaz-0909m")).toEqual({ kind: "agent", id: "opaz-0909m" });
        expect(classifyHref("agentmux://agent/a%20b/")).toEqual({ kind: "agent", id: "a b" });
        for (const href of ["agentmux://agent/", "agentmux://agent/x/stop", "agentmux://agent/x?do=stop", "agentmux://agent/a b"]) {
            expect(classifyHref(href)).toEqual({ kind: "blocked" });
        }
    });

    it("leaves everything else to the system handler", () => {
        for (const href of ["mailto:a@b.co", "ssh://host", "vscode://file/x", "docs/readme.md", "//cdn.example.com/x.js", "#top", "", "  "]) {
            expect(classifyHref(href)).toEqual({ kind: "other" });
        }
        expect(classifyHref(undefined)).toEqual({ kind: "other" });
    });
});
