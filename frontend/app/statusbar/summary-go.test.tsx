// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import { KIND_PLACES } from "./summary-kinds";

const goTo = vi.hoisted(() => vi.fn());
const isNewest = vi.hoisted(() => vi.fn(() => true));
vi.mock("@/app/notification/attention-go", () => ({ goToAttention: goTo, attentionClick: () => isNewest }));
const openPane = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: openPane }));
// A bare view is opened through the resolver (deeplinks/open-view.ts).
vi.mock("@/app/deeplinks/open-view", () => ({ openViewForPerson: (view: string) => openPane(view) }));
const openSettingsAt = vi.hoisted(() => vi.fn());
vi.mock("@/app/view/settings/open-settings", () => ({ openSettingsAt }));
const openVersionPanel = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/app-update", () => ({ openVersionPanel }));
const openVaultAt = vi.hoisted(() => vi.fn());
vi.mock("@/app/view/vault/open-vault", () => ({ openVaultAt }));

const isInAWindow = vi.hoisted(() => vi.fn());
const revealBlock = vi.hoisted(() => vi.fn());
vi.mock("@/app/util/reveal-block", () => ({ isInAWindow, revealBlock }));

import { goToSummaryRow } from "./summary-go";

afterEach(() => vi.clearAllMocks());

describe("goToSummaryRow", () => {
    it("reveals a pane, opens the Vault at a request and the Kanban from its row", async () => {
        const item = { blockId: "b1", name: "Korp", what: "", since: 0, local: true };
        await goToSummaryRow({ to: "pane", item });
        expect(goTo).toHaveBeenCalledWith(item);
        await goToSummaryRow({ to: "vault", id: "u1" });
        expect(openVaultAt).toHaveBeenCalledWith("u1");
        await goToSummaryRow({ to: "kanban" });
        expect(openPane).toHaveBeenCalledWith("kanban");
    });

    describe("a Vault request whose agent has a pane", () => {
        const click = { to: "vault", id: "r1", pane: "p1" } as const;

        it("goes to that pane, where its card is, while a window shows it", async () => {
            isInAWindow.mockResolvedValue(true);
            revealBlock.mockResolvedValue({ ok: true });
            await goToSummaryRow(click);
            expect(isInAWindow).toHaveBeenCalledWith("p1");
            expect(revealBlock).toHaveBeenCalledWith("p1", { source: "attention", quiet: true });
            expect(openVaultAt).not.toHaveBeenCalled();
        });

        it("opens the Vault at it for a parked agent: nothing is revealed, opened or started", async () => {
            isInAWindow.mockResolvedValue(false);
            await goToSummaryRow(click);
            expect(openVaultAt).toHaveBeenCalledWith("r1");
            expect(revealBlock).not.toHaveBeenCalled();
            expect(goTo).not.toHaveBeenCalled();
        });

        it("opens the Vault when the pane could not be shown after all, and leaves a person who went elsewhere there", async () => {
            isInAWindow.mockResolvedValue(true);
            revealBlock.mockResolvedValue({ ok: false, reason: "not-found" });
            await goToSummaryRow(click);
            expect(openVaultAt).toHaveBeenCalledWith("r1");
            openVaultAt.mockClear();
            revealBlock.mockResolvedValue({ ok: false, reason: "superseded" });
            await goToSummaryRow(click);
            expect(openVaultAt).not.toHaveBeenCalled();
        });

        it.each([true, false])("leaves a person who went elsewhere during the lookup there (in a window: %s)", async (shown) => {
            isInAWindow.mockImplementation(async () => {
                isNewest.mockReturnValueOnce(false);
                return shown;
            });
            await goToSummaryRow(click);
            expect(revealBlock).not.toHaveBeenCalled();
            expect(openVaultAt).not.toHaveBeenCalled();
        });
    });

    it("takes a request with no pane to where its kind is answered", async () => {
        await goToSummaryRow({ to: "app", kind: "widget", key: "k" });
        expect(openSettingsAt).toHaveBeenCalledWith("widgets");
        await goToSummaryRow({ to: "app", kind: "consent", key: "k" });
        expect(openSettingsAt).toHaveBeenCalledWith("devices");
        // A desktop request is answered in its own prompt, not in Settings: the Swarm is where its agent is.
        await goToSummaryRow({ to: "app", kind: "desktop", key: "k" });
        expect(openSettingsAt).not.toHaveBeenCalledWith("agents");
        expect(openPane).toHaveBeenCalledWith("swarm");
        await goToSummaryRow({ to: "app", kind: "upgrade", key: "k" });
        expect(openVersionPanel).toHaveBeenCalledTimes(1);
        await goToSummaryRow({ to: "app", kind: "vault", key: "u9" });
        expect(openVaultAt).toHaveBeenCalledWith("u9");
    });

    it("sends a kind answered in a pane, announced with no pane, to the Swarm", async () => {
        await goToSummaryRow({ to: "app", kind: "confirm", key: "k" });
        expect(openPane).toHaveBeenCalledWith("swarm");
    });

    it("has a place for every kind: none falls through unnamed", () => {
        for (const [kind, place] of Object.entries(KIND_PLACES)) expect(place.answer, kind).toBeTruthy();
    });
});
