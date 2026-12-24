// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The popup windows a pane lists: Take back on one an agent took over says so when it is refused.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";

import { BrowserPopupNotes } from "./browser-popups";

afterEach(cleanup);

function fakeModel(takeBack: () => Promise<void>) {
    return {
        popupWindowsAtom: () => [{ id: "p1", url: "https://a.example/", owner: "lark" }],
        popupFromAtom: () => undefined,
        showPopup: async () => {},
        closePopup: async () => {},
        takeBackPopup: takeBack,
    };
}

describe("BrowserPopupNotes", () => {
    it("says why Take back was refused, so the person knows the agent still has the window", async () => {
        render(() => <BrowserPopupNotes model={fakeModel(() => Promise.reject(new Error("srv said no"))) as never} />);
        fireEvent.click(screen.getByText("Take back"));
        await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Couldn't take it back: srv said no"));
    });

    it("shows nothing when Take back goes through", async () => {
        render(() => <BrowserPopupNotes model={fakeModel(async () => {}) as never} />);
        fireEvent.click(screen.getByText("Take back"));
        await Promise.resolve();
        expect(screen.queryByRole("alert")).toBeNull();
    });
});
