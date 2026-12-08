// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    settings: {} as Record<string, unknown>,
    hostInfo: (async () => ({})) as () => Promise<unknown>,
    written: [] as string[],
    loads: 0,
    facts: null as unknown,
    clipboardFails: false,
    offer: null as null | { state: string; version: string; message: string; checkedMs: number },
}));
const [updateSignal, setUpdateSignal] = createSignal<unknown>(null);

vi.mock("@/app/store/app-update", () => ({
    appUpdate: () => updateSignal(),
    viaStore: (s: { install?: string } | null) => s?.install === "windows-store",
    storeAnswer: () => h.offer,
    storePublishedNotListed: () => null,
    storeStandingLine: (offer: { state: string } | null) => (offer?.state === "none" ? "The Microsoft Store has no newer version" : "Not checked with the Microsoft Store yet"),
    loadAppUpdate: async () => {
        h.loads += 1;
    },
}));
vi.mock("@/store/global", () => ({
    getApi: () => ({ getHostInfo: () => h.hostInfo() }),
    getHostName: () => "narko",
    isDev: () => false,
    settingsAtom: () => h.settings,
}));
vi.mock("./host-facts", () => ({ useHostFacts: () => () => h.facts }));
vi.mock("@/util/clipboard", () => ({
    writeText: async (text: string) => {
        if (h.clipboardFails) throw new Error("no clipboard");
        h.written.push(text);
    },
}));

import { AboutMore } from "./InstancePanelDetails";

const about = () => ({
    version: "0.60.56",
    channel: "stable",
    buildLabel: "0.60.56",
    gitHash: "a3bd89a51d",
    buildTime: null,
    cefVersion: null,
    platform: "windows",
    arch: "x86_64",
});

beforeEach(() => {
    h.settings = { "update:autodownload": false };
    h.hostInfo = async () => ({ hostname: "NARKO", dataDir: "C:\\data" });
    h.written = [];
    h.facts = null;
    h.clipboardFails = false;
    h.loads = 0;
    setUpdateSignal({ state: "up-to-date", current: "0.60.56", checked_ms: Date.UTC(2026, 11, 4, 9, 0), install: "windows-setup", can_download: true });
});
afterEach(cleanup);

const shown = () => screen.queryAllByTestId("about-more-row").map((r) => r.textContent);

describe("AboutMore", () => {
    it("shows how it was installed, the update check, the update settings and the data folder", async () => {
        render(() => <AboutMore about={about} />);
        await waitFor(() => expect(shown().join("|")).toContain("Data folder"));
        const rows = shown().join("|");
        expect(rows).toContain("Installed asWindows, installer");
        expect(rows).toContain("UpdatesUp to date");
        expect(rows).toContain("Last checkDec 4, 2026 09:00 UTC");
        expect(rows).toContain("Update checksAutomatic");
        expect(rows).toContain("Update downloadOnly when asked");
        expect(rows).toContain("Data folderC:\\data");
        // The rows the About section shows itself are not repeated.
        expect(rows).not.toContain("Commit");
    });

    it("says what the Microsoft Store answered for a Store install, not the GitHub release", async () => {
        setUpdateSignal({ state: "available", latest: "0.60.60", current: "0.60.56", checked_ms: Date.UTC(2026, 11, 4, 9, 0), install: "windows-store", can_download: false });
        h.offer = { state: "none", version: "", message: "", checkedMs: Date.UTC(2026, 11, 4, 9, 5) };
        render(() => <AboutMore about={about} />);
        await waitFor(() => expect(shown().join("|")).toContain("Data folder"));
        expect(shown().join("|")).toContain("UpdatesThe Microsoft Store has no newer version");
        expect(shown().join("|")).not.toContain("0.60.60");
        h.offer = null;
    });

    it("shows when it was installed and who shares the data folder once srv has said", async () => {
        h.facts = {
            lan: { wanted: false, running: false, port: null, addresses: [], health: "off", missing: [] },
            installed_ms: Date.UTC(2026, 11, 3, 6, 0),
            shared_folder: {
                own: { version: "0.60.57", channel: "stable", headless: false },
                shared: true,
                others: [{ version: "0.60.56", channel: "stable", headless: true }],
                desktop_and_headless: true,
            },
        };
        render(() => <AboutMore about={about} />);
        await waitFor(() => expect(shown().join("|")).toContain("Data folder"));
        expect(shown().join("|")).toContain("Installed onDec 3, 2026 06:00 UTC");
        expect(shown().join("|")).toContain("Shared folderDesktop v0.60.57 (stable) (this one) + Headless server v0.60.56 (stable)");
    });

    it("asks the host for the update status when it has none yet", () => {
        setUpdateSignal(null);
        render(() => <AboutMore about={about} />);
        expect(h.loads).toBe(1);
        // Nothing about the install or the update check until the host has answered; the settings still show.
        expect(shown().join("|")).not.toContain("Installed as");
        expect(shown().join("|")).not.toContain("Updates");
    });

    it("leaves out the data folder when the page is served from another machine, or the host has none", async () => {
        h.hostInfo = async () => ({ hostname: "other-box", dataDir: "D:\\theirs" });
        render(() => <AboutMore about={about} />);
        await new Promise((r) => setTimeout(r, 0));
        expect(shown().join("|")).not.toContain("Data folder");
        cleanup();
        h.hostInfo = async () => ({});
        render(() => <AboutMore about={about} />);
        await new Promise((r) => setTimeout(r, 0));
        expect(shown().join("|")).not.toContain("Data folder");
    });

    it("does not say Copied when the clipboard write fails", async () => {
        const error = vi.spyOn(console, "error").mockImplementation(() => {});
        h.clipboardFails = true;
        render(() => <AboutMore about={about} />);
        await waitFor(() => expect(shown().join("|")).toContain("Data folder"));
        fireEvent.click(screen.getByTestId("copy-details"));
        await waitFor(() => expect(error).toHaveBeenCalled());
        expect(screen.getByTestId("copy-details")).toHaveTextContent("Copy details");
        error.mockRestore();
    });

    it("Copy details copies every row as text, and says Copied", async () => {
        render(() => <AboutMore about={about} />);
        await waitFor(() => expect(shown().join("|")).toContain("Data folder"));
        fireEvent.click(screen.getByTestId("copy-details"));
        await waitFor(() => expect(h.written).toHaveLength(1));
        expect(h.written[0]).toContain("AgentMux details");
        expect(h.written[0]).toContain("Version: v0.60.56");
        expect(h.written[0]).toContain("Commit: a3bd89a51d");
        expect(h.written[0]).toContain("Installed as: Windows, installer");
        expect(h.written[0]).toContain("Data folder: C:\\data");
        await waitFor(() => expect(screen.getByTestId("copy-details")).toHaveTextContent("Copied"));
    });
});
