// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Settings › Advanced › Files sent to agents: how much they take, split by whether their conversation is still there, and
 * the clean-up, which only a click on a panel that names the number and the size starts.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ measure: vi.fn(), clean: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AttachmentsSentFilesCommand: (...a: unknown[]) => h.measure(...a),
        AttachmentsCleanUpSentFilesCommand: (...a: unknown[]) => h.clean(...a),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { SETTINGS_INDEX, searchSettings } from "../settings-index";
import { SentFiles } from "./sent-files";

const MB = 1024 * 1024;
const part = (files: number, mb: number) => ({ files, bytes: mb * MB });
const usage = { kept: part(20, 200), gone: part(3, 40), copies: part(5, 60), measured_at_ms: 7 };
const clean = { ...usage, gone: part(0, 0), copies: part(0, 0), measured_at_ms: 8 };

const button = (name: string | RegExp) => screen.getByRole("button", { name });
async function measured() {
    render(() => <SentFiles />);
    fireEvent.click(button("See how much they take"));
    return screen.findByTestId("sent-files");
}

describe("SentFiles", () => {
    beforeEach(() => {
        h.measure.mockReset().mockResolvedValue(usage);
        h.clean.mockReset();
    });
    afterEach(() => cleanup());

    it("is found by search", () => {
        for (const query of ["disk space", "attachments", "sent files"]) {
            expect(searchSettings(SETTINGS_INDEX, query).map((e) => e.id), query).toContain("advanced.sent_files");
        }
    });

    it("reads nothing until it is asked, then shows the total and what is in conversations that are gone", async () => {
        render(() => <SentFiles />);
        expect(h.measure).not.toHaveBeenCalled();
        fireEvent.click(button("See how much they take"));
        const shown = await screen.findByTestId("sent-files");
        expect(shown).toHaveTextContent("300.0 MB in all");
        expect(shown).toHaveTextContent("Conversations you still have: 260.0 MB (20)");
        expect(shown).toHaveTextContent("Conversations that are gone: 40.0 MB (3)");
        expect(shown).toHaveTextContent("Second copies no agent changed for 30 days: 60.0 MB (5)");
    });

    it("asks in place with the number and the size, removes only on the person's click, and says what went", async () => {
        const shown = await measured();
        fireEvent.click(button("Clean up…"));
        const ask = screen.getByRole("group", { name: "Remove 8 files (100.0 MB)?" });
        expect(shown).toContainElement(ask);
        expect(ask.closest("[data-operator-only]")).not.toBeNull();
        expect(ask).toHaveTextContent("An agent that needs such a file again has to be sent it again.");
        fireEvent.click(button("Keep them"));
        expect(screen.queryByRole("group")).toBeNull();
        expect(h.clean).not.toHaveBeenCalled();

        h.clean.mockResolvedValue({ removed: part(7, 90), left: 1, usage: clean });
        fireEvent.click(button("Clean up…"));
        fireEvent.click(button("Remove them"));
        const done = await screen.findByRole("status");
        expect(h.clean).toHaveBeenCalledWith({}, { measured_at_ms: 7 }, { timeout: 600000 });
        expect(done).toHaveTextContent("Removed: 7 files (90.0 MB).");
        expect(done).toHaveTextContent("Not removed: 1.");
        expect(screen.getByTestId("sent-files")).toHaveTextContent("There is nothing to clean up.");
        expect(screen.queryByRole("button", { name: "Clean up…" })).toBeNull();
    });

    it("says why no conversation's files can go, and still offers the second copies", async () => {
        h.measure.mockResolvedValue({ ...usage, gone: part(0, 0), problem: "history_unreadable" });
        const shown = await measured();
        expect(shown).toHaveTextContent("Part of your history can't be read");
        fireEvent.click(button("Clean up…"));
        expect(screen.getByRole("group", { name: "Remove 5 files (60.0 MB)?" })).toBeTruthy();
    });

    it("shows a refused clean-up and lets the person look again", async () => {
        await measured();
        h.clean.mockRejectedValue(new Error("The files were measured again since."));
        fireEvent.click(button("Clean up…"));
        fireEvent.click(button("Remove them"));
        expect(await screen.findByRole("alert")).toHaveTextContent("measured again since");
        fireEvent.click(button("Measure again"));
        await vi.waitFor(() => expect(h.measure).toHaveBeenCalledTimes(2));
        await vi.waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    });
});
