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
