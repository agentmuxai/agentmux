// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Hovering the Browser pane's Profile button opens a card at once (no delay): the profile's name and kind, who is
// driving the pane, and at most two lines more. It reads only the pane's own state, goes when the pointer leaves, and
// stays shut while the button's menu is open.

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@floating-ui/dom", () => ({
    autoUpdate: vi.fn((_r: unknown, _f: unknown, update: () => void) => {
        update();
        return vi.fn();
    }),
    computePosition: vi.fn(() => Promise.resolve({ x: 0, y: 0 })),
    flip: vi.fn(() => ({})),
    offset: vi.fn(() => ({})),
    shift: vi.fn(() => ({})),
    size: vi.fn(() => ({})),
}));

const profiles = vi.hoisted(() => ({
    list: {
        work: { id: "work", name: "Work", color: "#3b82f6", agents_allowed: false },
        team: { id: "team", name: "Team", color: "#10b981", agents_allowed: true },
        quen: { id: "quen", name: "Quen", color: "#f59e0b", agents_allowed: false, owner_agent: "quen" },
    } as Record<string, unknown>,
}));
vi.mock("./browser-profiles", async (original) => ({
    ...(await original<typeof import("./browser-profiles")>()),
    followBrowserProfiles: () => {},
    loadBrowserProfiles: async () => {},
    userProfiles: () => [],
    profileById: (id: string) => profiles.list[id],
}));
vi.mock("@/app/store/agent-names", () => ({
    followAgentNames: () => {},
    agentDisplayName: (id: string) => ({ quen: "Quen", "tess-2": "Tess" })[id] ?? id,
}));

import type { BrowserViewModel } from "./browser-model";
import { profileCardRows, type ProfileCardInput } from "./browser-profile-card";
import { BrowserProfileButton } from "./browser-profile-menu";

afterEach(() => cleanup());

const name = (id: string) => ({ quen: "Quen", "tess-2": "Tess" })[id] ?? id;
const input = (extra: Partial<ProfileCardInput> = {}): ProfileCardInput => ({
    identity: { kind: "personal" },
    tookControl: false,
    paused: false,
    allowedOrigins: [],
    agentName: name,
    ...extra,
});

describe("what the card says", () => {
    it("names each kind of profile", () => {
        expect(profileCardRows(input()).name).toBe("Personal");
        expect(profileCardRows(input()).kind).toBe("Your own saved sign-ins");
        const incognito = profileCardRows(input({ identity: { kind: "incognito" } }));
        expect([incognito.name, incognito.kind]).toEqual(["Incognito", "Cookies, history and site data are gone when the tab closes"]);
        const own = profileCardRows(
            input({ identity: { kind: "profile", id: "work" }, profile: { name: "Work", agents_allowed: false } })
        );
        expect([own.name, own.kind]).toEqual(["Work", "Your profile"]);
        const shared = profileCardRows(
            input({ identity: { kind: "profile", id: "team" }, profile: { name: "Team", agents_allowed: true } })
        );
        expect(shared.kind).toBe("Your profile, shared with agents");
        const agent = profileCardRows(
            input({
                identity: { kind: "profile", id: "quen" },
                profile: { name: "Quen", agents_allowed: false, owner_agent: "quen" },
            })
        );
        expect(agent.kind).toBe("Quen's own profile");
        const gone = profileCardRows(input({ identity: { kind: "profile", id: "x" } }));
        expect([gone.name, gone.kind]).toEqual(["A deleted profile", "This profile was deleted"]);
    });

    it("says who is driving the pane", () => {
        expect(profileCardRows(input()).driver).toBe("Driven by you");
        expect(profileCardRows(input({ takenFrom: "tess-2" })).driver).toBe("Driven by you (taken from Tess)");
        expect(profileCardRows(input({ driver: "tess-2" })).driver).toBe("Driven by Tess");
        expect(profileCardRows(input({ driver: "tess-2", tookControl: true })).driver).toBe(
            "Driven by Tess (took control)"
        );
        expect(profileCardRows(input({ driver: "tess-2", paused: true })).driver).toBe("Tess is paused here");
    });

    it("adds auto-approve and the site limit, at most two lines, only while an agent drives", () => {
        const driven = input({
            driver: "tess-2",
            allowedOrigins: ["https://a.com", "https://b.com"],
            autoApprove: { always: false, minutesLeft: 12, offSites: false },
        });
        expect(profileCardRows(driven).notes).toEqual(["Auto-approve on, 12 min left", "Limited to 2 sites"]);
        expect(profileCardRows({ ...driven, allowedOrigins: ["https://a.com"], autoApprove: undefined }).notes).toEqual(
            ["Limited to 1 site"]
        );
        expect(
            profileCardRows({ ...driven, autoApprove: { always: true, minutesLeft: 1, offSites: false } }).notes[0]
        ).toBe("Auto-approve on, always, until you revoke it in Settings");
        // Off the grant's sites it holds nothing, and the card does not say it is on.
        expect(
            profileCardRows({ ...driven, autoApprove: { always: false, minutesLeft: 12, offSites: true } }).notes[0]
        ).toBe("Auto-approve paused: this page is off its sites");
        expect(profileCardRows({ ...driven, driver: undefined }).notes).toEqual([]);
        expect(profileCardRows(input()).notes).toEqual([]);
    });
});

/** A pane's model with the state the card reads. */
function pane(meta: Record<string, unknown>, extra: Partial<Record<string, () => unknown>> = {}) {
    return {
        blockId: "b1",
        meta: () => meta,
        urlAtom: () => "https://example.com/",
        driverAgentAtom: () => meta["browser:owner_agent"] as string | undefined,
        tookControlAtom: () => meta["browser:took_control"] === true,
        lastDriverAtom: () => undefined,
        pausedAtom: () => meta["browser:paused"] === true,
        allowedOriginsAtom: () => (meta["browser:allowed_origins"] as string[] | undefined) ?? [],
        bypassAtom: () => undefined,
        bypassMinutesLeft: () => 0,
        bypassPaused: () => false,
        ...extra,
    } as unknown as BrowserViewModel;
}

const mount = (model: BrowserViewModel) => {
    const view = render(() => <BrowserProfileButton model={model} home={() => "https://example.com/"} />);
    const anchor = view.container.querySelector(".ui-tooltip-anchor") as HTMLElement;
    const button = view.container.querySelector(".browser-profile-btn") as HTMLElement;
    const card = () => document.body.querySelector("[data-testid='browser-profile-card']");
    return { anchor, button, card };
};
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("the Profile button's card", () => {
    it("opens as the pointer enters, with no delay, and closes as it leaves", async () => {
        const m = mount(pane({ "browser:identity": "profile:work" }));
        expect(m.card()).toBeNull();
        fireEvent.mouseEnter(m.anchor);
        await tick();
        expect(m.card()?.textContent).toContain("Work");
        expect(m.card()?.textContent).toContain("Your profile");
        expect(m.card()?.textContent).toContain("Driven by you");
        fireEvent.mouseLeave(m.anchor);
        await tick();
        expect(m.card()).toBeNull();
    });

    it("shows who drives the pane and its site limit", async () => {
        const m = mount(
            pane({
                "browser:identity": "profile:quen",
                "browser:owner_agent": "tess-2",
                "browser:allowed_origins": ["https://a.com"],
            })
        );
        fireEvent.mouseEnter(m.anchor);
        await tick();
        const text = m.card()?.textContent ?? "";
        expect(text).toContain("Quen's own profile");
        expect(text).toContain("Driven by Tess");
        expect(text).toContain("Limited to 1 site");
    });

    it("opens on keyboard focus and closes when focus leaves", async () => {
        const m = mount(pane({}));
        m.button.focus();
        await tick();
        expect(m.card()?.textContent).toContain("Personal");
        m.button.blur();
        await tick();
        expect(m.card()).toBeNull();
    });

    it("is gone while the menu is open", async () => {
        const m = mount(pane({}));
        fireEvent.mouseEnter(m.anchor);
        await tick();
        expect(m.card()).not.toBeNull();
        fireEvent.click(m.button);
        await tick();
        expect(m.card()).toBeNull();
    });
});
