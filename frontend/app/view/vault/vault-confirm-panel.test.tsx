// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** "Confirm it's you" opens low in a card that scrolls: in a short, zoomed pane its buttons were below the card's
 *  edge, so the card is scrolled to show the panel. jsdom lays nothing out, so the scroll itself is stood in for. */

import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const { revealDetail } = vi.hoisted(() => ({ revealDetail: vi.fn() }));
vi.mock("@/app/element/ui/detail-reveal", () => ({ revealDetail }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({}) }));

import { VaultConfirmPanel } from "./vault-confirm-panel";

afterEach(cleanup);

describe("the confirm panel", () => {
    it("brings the whole of itself into view when it opens, its own top staying in sight", async () => {
        render(() => (
            <VaultConfirmPanel
                way="passphrase"
                what="Intranet (password)"
                use="revealed"
                setting={false}
                waitSecs={0}
                answer={async () => ({ confirmed: true })}
                onConfirmed={() => {}}
                onCancel={() => {}}
            />
        ));
        const panel = screen.getByRole("group", { name: "Confirm it's you" });
        await waitFor(() => expect(revealDetail).toHaveBeenCalledWith(panel, panel));
    });
});

describe("the confirm panel's answer", () => {
    const panel = (setting: boolean, use: "revealed" | "exported" = "revealed") =>
        render(() => (
            <VaultConfirmPanel
                way="passphrase"
                what="Intranet (password)"
                use={use}
                setting={setting}
                waitSecs={0}
                answer={async () => ({ confirmed: true })}
                onConfirmed={() => {}}
                onCancel={() => {}}
            />
        ));
    const group = () => screen.getByRole("group", { name: "Confirm it's you" });

    it("is marked as the person's own when it asks", () => {
        panel(false);
        expect(screen.getByRole("button", { name: "Confirm" }).closest("[data-operator-only]")).toBe(group());
    });

    it("is marked as the person's own when a passphrase is first chosen", () => {
        panel(true);
        expect(screen.getByRole("button", { name: "Confirm" }).closest("[data-operator-only]")).toBe(group());
    });

    it("says, when a passphrase is first chosen for an export, that the export follows", () => {
        panel(true, "exported");
        expect(group().textContent).toContain("exports every secret you chose, unencrypted");
        cleanup();
        panel(true);
        expect(group().textContent).not.toContain("unencrypted");
    });
});
