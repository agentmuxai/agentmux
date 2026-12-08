// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const harness = vi.hoisted(() => ({ rememberedSignins: vi.fn() }));

vi.mock("@/util/app-api", () => ({
    getApi: () => ({ approvals: { rememberedSignins: (...args: unknown[]) => harness.rememberedSignins(...args) } }),
}));

import { RememberedSignins } from "./remembered-signins";

const personal = {
    profile: "personal",
    origin: "https://pulse.example",
    realm: "Admin",
    proxy: false,
    masked_username: "al***",
};

const other = {
    profile: "profile:work",
    origin: "https://other.example",
    realm: "",
    proxy: true,
    masked_username: "bo***",
};

afterEach(() => {
    cleanup();
    harness.rememberedSignins.mockReset();
});

describe("RememberedSignins", () => {
    it("renders nothing when the profile has no remembered sign-in", async () => {
        harness.rememberedSignins.mockResolvedValue({ signins: [] });
        const { container } = render(() => <RememberedSignins profile="personal" name="Personal" />);
        await vi.waitFor(() => expect(harness.rememberedSignins).toHaveBeenCalledWith({}));
        expect(container.querySelector("[data-operator-only]")).toBeNull();
        expect(screen.queryByRole("button", { name: "Forget" })).toBeNull();
    });

    it("lists this profile's remembered sign-in, marked so an agent cannot press Forget", async () => {
        harness.rememberedSignins.mockResolvedValue({ signins: [personal, other] });
        const { container } = render(() => <RememberedSignins profile="personal" name="Personal" />);
        expect(await screen.findByRole("group", { name: "Remembered sign-ins for Personal" })).toBeTruthy();
        const panel = container.querySelector("[data-operator-only]");
        expect(panel?.textContent).toContain("https://pulse.example says: Admin");
        expect(panel?.textContent).toContain("Account al***");
        expect(panel?.textContent).not.toContain("https://other.example");
        expect(panel?.textContent).not.toContain("Proxy");
        expect(screen.getByRole("button", { name: "Forget" })).toBeTruthy();
    });

    it("shows a proxy sign-in by its origin", async () => {
        harness.rememberedSignins.mockResolvedValue({ signins: [other] });
        render(() => <RememberedSignins profile="profile:work" name="Work" />);
        const panel = await screen.findByRole("group", { name: "Remembered sign-ins for Work" });
        expect(panel.textContent).toContain("https://other.example");
        expect(panel.textContent).not.toContain("says:");
        expect(panel.textContent).toContain("Proxy");
        expect(panel.textContent).toContain("Account bo***");
    });

    it("forgets that sign-in and shows the list the host returns", async () => {
        harness.rememberedSignins.mockResolvedValueOnce({ signins: [personal] }).mockResolvedValueOnce({ signins: [] });
        render(() => <RememberedSignins profile="personal" name="Personal" />);
        fireEvent.click(await screen.findByRole("button", { name: "Forget" }));
        await vi.waitFor(() => expect(screen.queryByRole("button", { name: "Forget" })).toBeNull());
        expect(harness.rememberedSignins).toHaveBeenLastCalledWith({
            forget: true,
            profile: "personal",
            origin: "https://pulse.example",
            realm: "Admin",
            proxy: false,
        });
    });

    it("keeps the list and says so when Forget fails", async () => {
        harness.rememberedSignins.mockResolvedValueOnce({ signins: [personal] }).mockRejectedValueOnce(new Error("no"));
        render(() => <RememberedSignins profile="personal" name="Personal" />);
        fireEvent.click(await screen.findByRole("button", { name: "Forget" }));
        expect((await screen.findByRole("alert")).textContent).toContain("Couldn't forget that sign-in");
        expect(screen.getByRole("button", { name: "Forget" })).toBeTruthy();
    });
});
