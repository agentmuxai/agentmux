// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { AppUpdateStatus } from "@/types/rpc/AppUpdateStatus";
import { detailRows, detailsText, installWords, lastCheckLine, sharedFolderLine, updateLine, type DetailsInput } from "./instance-panel-details";

const about = {
    version: "0.60.56",
    channel: "stable",
    buildLabel: "0.60.56",
    gitHash: "a3bd89a51d",
    buildTime: Date.UTC(2026, 11, 3, 5, 30),
    cefVersion: "140.1.0",
    platform: "windows",
    arch: "x86_64",
};
const update = (over: Partial<AppUpdateStatus>): AppUpdateStatus =>
    ({ state: "up-to-date", current: "0.60.56", checked_ms: Date.UTC(2026, 11, 4, 9, 0), install: "windows-setup", can_download: true, ...over }) as AppUpdateStatus;
const input = (over: Partial<DetailsInput> = {}): DetailsInput => ({
    about,
    update: update({}),
    autoUpdate: { check: true, download: true },
    dataDir: "C:\\Users\\me\\.agentmux\\channels\\stable\\data",
    isDev: false,
    ...over,
});
const labels = (i: DetailsInput) => detailRows(i).map(([l]) => l);

describe("installWords", () => {
    it("names each install in plain words, and says nothing for an unknown one", () => {
        expect(installWords("windows-store")).toBe("Windows, Microsoft Store");
        expect(installWords("linux-package")).toBe("Linux, package manager");
        expect(installWords("unknown")).toBeNull();
        expect(installWords(undefined)).toBeNull();
        expect(installWords("")).toBeNull();
        expect(installWords("some-new-kind")).toBe("some-new-kind");
    });
});

describe("updateLine", () => {
    it("says what the last check found, short enough for one line", () => {
        expect(updateLine(update({}))).toBe("Up to date");
        expect(updateLine(update({ state: "available", latest: "0.60.60" }))).toBe("v0.60.60 is available");
        expect(updateLine(update({ state: "local-build", latest: "0.60.60" }))).toBe("A local build; latest release v0.60.60");
    });

    it("says it was not checked yet, and nothing before the host has answered", () => {
        expect(updateLine(update({ state: "unknown", checked_ms: 0 }))).toBe("Not checked yet");
        expect(updateLine(update({ state: "unknown" }))).toBe("Unknown");
        expect(updateLine(null)).toBeNull();
    });
});

describe("lastCheckLine", () => {
    it("is when the last check answered, and nothing when none has", () => {
        expect(lastCheckLine(update({}))).toBe("Dec 4, 2026 09:00 UTC");
        expect(lastCheckLine(update({ checked_ms: 0 }))).toBeNull();
        expect(lastCheckLine(null)).toBeNull();
    });
});

describe("sharedFolderLine", () => {
    const own = { version: "0.60.57", channel: "stable", headless: false };
    const server = { version: "0.60.56", channel: "stable", headless: true };

    it("names who shares the data folder, and says so when it is only this one", () => {
        expect(sharedFolderLine({ own, shared: true, others: [], desktop_and_headless: false, deferred: null })).toBe("Only this one");
        expect(sharedFolderLine({ own, shared: true, others: [server], desktop_and_headless: true, deferred: null })).toBe(
            "Desktop v0.60.57 (stable) (this one) + Headless server v0.60.56 (stable)"
        );
        expect(sharedFolderLine({ own: server, shared: true, others: [{ ...own, channel: "" }], desktop_and_headless: true, deferred: null })).toBe(
            "Headless server v0.60.56 (stable) (this one) + Desktop v0.60.57"
        );
    });

    it("says when this one does not use it, and nothing when there is none", () => {
        expect(sharedFolderLine({ own, shared: false, others: [server], desktop_and_headless: false, deferred: null })).toBe("Not used by this one");
        expect(sharedFolderLine(null)).toBeNull();
        expect(sharedFolderLine(undefined)).toBeNull();
    });
});

describe("detailRows", () => {
    it("lists what a supporter needs, in order", () => {
        expect(labels(input())).toEqual([
            "Version", "Channel", "Commit", "Installed as", "Runtime", "CEF", "Built", "Updates", "Last check", "Update checks", "Update download", "Data folder",
        ]);
        const rows = Object.fromEntries(detailRows(input()));
        expect(rows["Installed as"]).toBe("Windows, installer");
        expect(rows["Update checks"]).toBe("Automatic");
        expect(rows["Runtime"]).toBe("windows · x86_64");
    });

    it("adds when it was installed and who shares the data folder, once srv has said", () => {
        const facts = {
            lan: { wanted: true, running: true, port: 7000, addresses: ["203.0.113.5"], health: "healthy", missing: [] },
            installed_ms: Date.UTC(2026, 11, 3, 6, 0),
            shared_folder: { own: { version: "0.60.57", channel: "stable", headless: true }, shared: true, others: [], desktop_and_headless: false, deferred: null },
        };
        const rows = Object.fromEntries(detailRows(input({ facts })));
        expect(rows["Installed on"]).toBe("Dec 3, 2026 06:00 UTC");
        expect(rows["Shared folder"]).toBe("Only this one");
        expect(detailsText(input({ facts }))).toContain("Installed on: Dec 3, 2026 06:00 UTC");
        expect(labels(input())).not.toContain("Installed on");
        expect(labels(input({ facts: { ...facts, installed_ms: null, shared_folder: null } }))).not.toContain("Shared folder");
    });

    it("shows the build only when it says more than the version, and marks a dev build", () => {
        expect(labels(input())).not.toContain("Build");
        const local = detailRows(input({ about: { ...about, buildLabel: "0.60.56-local.abc123" }, isDev: true }));
        expect(local[0]).toEqual(["Version", "v0.60.56 (dev)"]);
        expect(local).toContainEqual(["Build", "0.60.56-local.abc123"]);
    });

    it("leaves out a row the host has nothing for", () => {
        const rows = labels(
            input({ update: null, dataDir: null, about: { ...about, gitHash: null, cefVersion: null, buildTime: null } })
        );
        expect(rows).toEqual(["Version", "Channel", "Runtime", "Update checks", "Update download"]);
    });

    it("tells a Store install's update status in the Store's words, not GitHub's", () => {
        const store = input({ update: update({ install: "windows-store", state: "available", latest: "0.60.60" }), storeLine: "The Microsoft Store has no newer version" });
        expect(detailRows(store)).toContainEqual(["Updates", "The Microsoft Store has no newer version"]);
        expect(detailsText(store)).not.toContain("0.60.60");
        expect(detailRows(store).map(([l]) => l)).not.toContain("Last check");
    });

    it("says the checks and the download wait for the person when they are switched off", () => {
        const rows = detailRows(input({ autoUpdate: { check: false, download: false } }));
        expect(rows).toContainEqual(["Update checks", "Only when asked"]);
        expect(rows).toContainEqual(["Update download", "Only when asked"]);
    });
});

describe("detailsText", () => {
    it("is one line per row under a heading, with nothing else in it", () => {
        const text = detailsText(input());
        expect(text.split("\n")[0]).toBe("AgentMux details");
        expect(text).toContain("Version: v0.60.56");
        expect(text).toContain("Data folder: C:\\Users\\me\\.agentmux\\channels\\stable\\data");
        expect(text.split("\n")).toHaveLength(1 + detailRows(input()).length);
        expect(text.toLowerCase()).not.toMatch(/token|secret|key|password/);
    });
});
