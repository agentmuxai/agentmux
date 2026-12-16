// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it } from "vitest";
import { loadConsentedFolders, macProtectedFolderIn, rememberConsentedFolder } from "./mac-protected-folders";

const HOME = "/Users/me";
const at = (p: string) => macProtectedFolderIn(p, HOME);

describe("macProtectedFolderIn", () => {
    it("names Desktop, Documents and Downloads and everything inside them", () => {
        expect(at("/Users/me/Documents")).toEqual({ root: "/Users/me/Documents", label: "Documents" });
        expect(at("/Users/me/Documents/repo/src/a.ts")).toEqual({ root: "/Users/me/Documents", label: "Documents" });
        expect(at("/Users/me/Desktop/x.md")).toEqual({ root: "/Users/me/Desktop", label: "Desktop" });
        expect(at("/Users/me/Downloads/y.png")?.label).toBe("Downloads");
    });

    it("compares names ignoring case, as APFS does", () => {
        expect(at("/users/ME/documents/a")?.label).toBe("Documents");
    });

    it("treats iCloud Drive and other apps' data as protected, labelled by their own folder", () => {
        expect(at("/Users/me/Library/Mobile Documents/com~apple~CloudDocs/a")).toEqual({
            root: "/Users/me/Library/Mobile Documents",
            label: "iCloud Drive",
        });
        expect(at("/Users/me/Library/Mail/V10")).toEqual({ root: "/Users/me/Library/Mail", label: "Mail" });
        expect(at("/Users/me/Library/Group Containers/x")?.label).toBe("Group Containers");
    });

    it("treats a volume as protected, labelled by its name, but not /Volumes itself", () => {
        expect(at("/Volumes/Backup/repo")).toEqual({ root: "/Volumes/Backup", label: "Backup" });
        expect(at("/Volumes")).toBeNull();
    });

    it("leaves AgentMux's own folders and the rest of Home alone", () => {
        for (const p of [
            "/Users/me",
            "/Users/me/.agentmux/agents/a",
            "/Users/me/code/repo",
            "/Users/me/Library/Application Support/Cursor",
            "/Users/me/Library/Caches",
            "/Users/me/DocumentsOld",
            "/Users/other/Documents",
            "/tmp/Documents",
        ]) {
            expect(at(p), p).toBeNull();
        }
    });

    it("never judges a relative path or one holding ..", () => {
        expect(at("Documents/x")).toBeNull();
        expect(at("/Users/me/code/../Documents")).toBeNull();
    });
});

describe("consent", () => {
    beforeEach(() => localStorage.clear());

    it("remembers a folder once the person let AgentMux into it", () => {
        expect(loadConsentedFolders().has("/Users/me/Documents")).toBe(false);
        rememberConsentedFolder("/Users/me/Documents");
        expect(loadConsentedFolders().has("/Users/me/Documents")).toBe(true);
    });
});
