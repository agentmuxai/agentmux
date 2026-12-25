// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings → Browser, the profile rows: a row keeps what the person is doing in it when the list loads again. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const list = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListBrowserProfilesCommand: () => list() } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/domain-store", () => ({ createDomainStore: () => ({ follow: () => {} }) }));
vi.mock("@/app/store/global", () => ({ settingsAtom: () => ({}) }));
vi.mock("@/app/store/browser-pause-all", () => ({
    browserPauseAll: () => ({ paused: false }),
    setAgentBrowsingPaused: async () => {},
    startBrowserPauseAll: () => {},
}));
vi.mock("@/app/view/browser/browser-profile-menu", () => ({ ProfileBadge: () => null }));
vi.mock("@/app/components/palette-swatches", () => ({ PaletteSwatches: () => null }));
vi.mock("./remembered-signins", () => ({ RememberedSignins: () => null }));
vi.mock("./agent-site-grants", () => ({ AGENT_SITE_GRANTS_SETTING: {}, AgentSiteGrants: () => null }));
vi.mock("../settings-controls", () => ({
    set: () => {},
    NumberControl: () => null,
    SectionHeader: () => null,
    SettingRow: () => null,
    ToggleControl: () => null,
}));

import { loadBrowserProfiles } from "@/app/view/browser/browser-profiles";
import { ProfileEditor } from "./browser-section";

const profile = (id: string, name: string, owner_agent?: string) => ({ id, name, color: "#888888", agents_allowed: false, owner_agent });

/** Srv answers with these: new objects every time, as over the wire. */
async function load(...profiles: ReturnType<typeof profile>[]) {
    list.mockResolvedValue({ profiles: profiles.map((p) => ({ ...p })), signins: {} });
    await loadBrowserProfiles();
}

const nameInput = (name: string) => screen.getByLabelText(`Name of ${name}`) as HTMLInputElement;

describe("Settings → Browser profile rows", () => {
    afterEach(() => cleanup());

    it("keeps the name being typed and the focus when another profile appears", async () => {
        await load(profile("p1", "Work"));
        render(() => <ProfileEditor />);
        const input = nameInput("Work");
        input.focus();
        fireEvent.input(input, { target: { value: "Wor" } });
        await load(profile("p1", "Work"), profile("p2", "Helper", "helper"));
        expect(nameInput("Work")).toBe(input);
        expect(input.value).toBe("Wor");
        expect(document.activeElement).toBe(input);
    });

    it("keeps an open delete confirm", async () => {
        await load(profile("p1", "Work"));
        render(() => <ProfileEditor />);
        fireEvent.click(screen.getByRole("button", { name: /Delete/ }));
        const confirm = screen.getByRole("button", { name: /Work/ });
        await load(profile("p1", "Work"), profile("p2", "Play"));
        expect(confirm.isConnected).toBe(true);
    });

    it("shows a rename made elsewhere in a row nobody is editing, and drops a deleted profile", async () => {
        await load(profile("p1", "Work"), profile("p2", "Play"));
        render(() => <ProfileEditor />);
        await load(profile("p1", "Office"));
        expect(nameInput("Office").value).toBe("Office");
        expect(screen.queryByLabelText("Name of Play")).toBeNull();
    });
});
