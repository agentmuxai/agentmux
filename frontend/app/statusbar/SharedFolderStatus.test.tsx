// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    facts: null as null | {
        shared_folder: {
            own: { version: string; channel: string; headless: boolean };
            shared: boolean;
            others: { version: string; channel: string; headless: boolean }[];
            desktop_and_headless: boolean;
            deferred: null | {
                label: string;
                pid: number;
                version: string;
                channel: string;
                headless: boolean;
                advice: string;
            };
        } | null;
    },
    openVersionPanel: vi.fn(),
}));

vi.mock("./host-facts", () => ({ useHostFacts: () => () => h.facts }));
vi.mock("@/store/app-update", () => ({ openVersionPanel: h.openVersionPanel }));

import { SharedFolderStatus } from "./SharedFolderStatus";

afterEach(() => {
    cleanup();
    h.facts = null;
    h.openVersionPanel.mockClear();
});

describe("SharedFolderStatus", () => {
    it("shows nothing when the shared folder is in use by this srv", () => {
        h.facts = {
            shared_folder: {
                own: { version: "0.60.12", channel: "stable", headless: false },
                shared: true,
                others: [],
                desktop_and_headless: false,
                deferred: null,
            },
        };
        const view = render(() => <SharedFolderStatus />);
        expect(view.queryByText("Running without your accounts")).toBeNull();
    });

    it("names the srv that holds the folder, its advice, and opens the version panel as the fix", () => {
        h.facts = {
            shared_folder: {
                own: { version: "0.60.12", channel: "stable", headless: false },
                shared: false,
                others: [{ version: "0.60.10", channel: "headless", headless: true }],
                desktop_and_headless: false,
                deferred: {
                    label: "AgentMux 0.60.10 (headless)",
                    pid: 42,
                    version: "0.60.10",
                    channel: "headless",
                    headless: true,
                    advice: "Update AgentMux 0.60.10 (headless) to 0.60.12, or close it, then restart this one.",
                },
            },
        };
        const view = render(() => <SharedFolderStatus />);
        const chip = view.getByRole("button", { name: "Running without your accounts" });
        fireEvent.click(chip);
        expect(screen.getByRole("dialog", { name: "Running without your accounts" })).toBeTruthy();
        expect(screen.getByText("running without your accounts: AgentMux 0.60.10 (headless) (pid 42) holds the shared folder")).toBeTruthy();
        expect(screen.getByText("Update AgentMux 0.60.10 (headless) to 0.60.12, or close it, then restart this one.")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Version & updates" }));
        expect(h.openVersionPanel).toHaveBeenCalledTimes(1);
    });
});
