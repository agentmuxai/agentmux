// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings › Devices › This install's Jekt card: the card and fingerprint from `jekt.install_card`, and the two copy buttons. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const read = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { JektInstallCardCommand: (...args: unknown[]) => read(...args) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const copied: string[] = [];
let clipboardFails = false;
vi.mock("@/util/clipboard", () => ({
    writeText: (text: string) => (clipboardFails ? Promise.reject(new Error("no clipboard tool")) : (copied.push(text), Promise.resolve())),
}));

import { JektInstallCard } from "./jekt-install-card";

const CARD = '{"instance":"wyxim75c6m5p4ywv22ywilqwee","key":"7UkoxijRwsbq6QM4kFmVYSlZJzpcY_k2NsFGFKyHN9E","name":"narko"}';
const answer = { card: CARD, name: "narko", instance: "wyxim75c6m5p4ywv22ywilqwee", key: "7UkoxijRwsbq6QM4kFmVYSlZJzpcY_k2NsFGFKyHN9E", fingerprint: "ABCD-EFGH-IJKL" };

describe("This install's Jekt card", () => {
    beforeEach(() => {
        read.mockReset();
        copied.length = 0;
        clipboardFails = false;
    });
    afterEach(cleanup);

    it("shows the fingerprint and the card, in place", async () => {
        read.mockResolvedValue(answer);
        render(() => <JektInstallCard />);
        expect((await screen.findByTestId("jekt-card-fingerprint")).textContent).toBe("ABCD-EFGH-IJKL");
        expect((screen.getByLabelText("This install's Jekt card") as HTMLTextAreaElement).value).toBe(CARD);
        expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("copies the card with one button and the fingerprint with the other", async () => {
        read.mockResolvedValue(answer);
        render(() => <JektInstallCard />);
        fireEvent.click(await screen.findByRole("button", { name: "Copy card" }));
        await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Card copied."));
        fireEvent.click(screen.getByRole("button", { name: "Copy fingerprint" }));
        await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Fingerprint copied."));
        expect(copied).toEqual([CARD, "ABCD-EFGH-IJKL"]);
    });

    it("says so when the clipboard takes nothing, with the text still on screen to copy by hand", async () => {
        read.mockResolvedValue(answer);
        clipboardFails = true;
        render(() => <JektInstallCard />);
        fireEvent.click(await screen.findByRole("button", { name: "Copy card" }));
        await waitFor(() => expect(screen.getByRole("status").textContent).toContain("Could not copy"));
        expect((screen.getByLabelText("This install's Jekt card") as HTMLTextAreaElement).value).toBe(CARD);
    });

    it("says why when srv has no card to give", async () => {
        read.mockRejectedValue(new Error("this machine has no identity store to pair with"));
        render(() => <JektInstallCard />);
        expect((await screen.findByRole("alert")).textContent).toContain("no identity store");
        expect(screen.queryByRole("button", { name: "Copy card" })).toBeNull();
    });
});
