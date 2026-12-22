// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The strip of uses that stand out (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md §4.3):
// hidden with none, a count and Review, a row each with This is fine and Turn off for this agent, and no question asked.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { UseNotice } from "./vault-store";

let listed: UseNotice[] = [];
let loadFailure: Error | undefined;
const noticeIsFine = vi.fn<(n: Pick<UseNotice, "agent" | "entry_id" | "kind" | "detail">) => Promise<unknown>>();
const turnAgentOff = vi.fn<(agent: string) => Promise<unknown>>();
vi.mock("./vault-store", () => ({
    loadUseNotices: () => (loadFailure ? Promise.reject(loadFailure) : Promise.resolve(listed)),
    noticeIsFine: (n: Pick<UseNotice, "agent" | "entry_id" | "kind" | "detail">) => noticeIsFine(n),
    turnAgentOff: (agent: string) => turnAgentOff(agent),
}));

import { noticeSentence, VaultNotices } from "./vault-notices";

const notice = (over: Partial<UseNotice>): UseNotice => ({ kind: "first", agent: "builder", entry_id: "e1", label: "Deploy key", at: Date.now() - 60_000, detail: "", ...over });

beforeEach(() => {
    listed = [];
    loadFailure = undefined;
    noticeIsFine.mockReset().mockImplementation(async () => {
        listed = [];
        return {};
    });
    turnAgentOff.mockReset().mockResolvedValue({});
});
afterEach(cleanup);

describe("the words", () => {
    it("says what stood out for each kind", () => {
        expect(noticeSentence(notice({}))).toContain("for the first time");
        expect(noticeSentence(notice({ kind: "burst", detail: "9" }))).toContain("9 times");
        expect(noticeSentence(notice({ kind: "host", detail: "host-b" }))).toContain("host-b");
    });
});

describe("the strip", () => {
    it("is hidden while nothing stands out", async () => {
        const { container } = render(() => <VaultNotices />);
        await Promise.resolve();
        expect(container.querySelector(".vault-changes")).toBeNull();
    });

    it("shows a load error in the strip", async () => {
        loadFailure = new Error("notice storage unavailable");
        render(() => <VaultNotices />);
        await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("notice storage unavailable"));
    });

    it("hides a notice the person says is fine, asking nothing first", async () => {
        listed = [notice({})];
        const { container } = render(() => <VaultNotices />);
        await waitFor(() => expect(container.querySelector(".vault-changes")).not.toBeNull());
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        fireEvent.click(screen.getByRole("button", { name: "This is fine" }));
        await waitFor(() => expect(noticeIsFine).toHaveBeenCalledWith(expect.objectContaining({ agent: "builder", entry_id: "e1", kind: "first" })));
        await waitFor(() => expect(container.querySelector(".vault-changes")).toBeNull());
    });

    it("turns the agent off from its notice", async () => {
        listed = [notice({ kind: "burst", detail: "9" })];
        render(() => <VaultNotices />);
        await waitFor(() => screen.getByRole("button", { name: "Review" }));
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        fireEvent.click(screen.getByRole("button", { name: "Turn off for this agent" }));
        await waitFor(() => expect(turnAgentOff).toHaveBeenCalledWith("builder"));
    });
});
