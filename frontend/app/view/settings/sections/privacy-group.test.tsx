// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ writes: [] as string[] }));

vi.mock("@/app/store/global", async () => {
    const { createSignal } = await import("solid-js");
    const [settings, setSettings] = createSignal<unknown>(undefined);
    return { settingsAtom: settings, __setSettings: setSettings };
});
vi.mock("../settings-controls", async (orig) => {
    const actual = await orig<typeof import("../settings-controls")>();
    return { ...actual, set: (key: string, value: unknown) => h.writes.push(`${key}=${JSON.stringify(value)}`) };
});

import * as globalStore from "@/app/store/global";
import { PrivacyGroup } from "./privacy-group";

const setSettings = (v: unknown) => (globalStore as any).__setSettings(v);
const row = (id: string) => document.getElementById(`setting-advanced.privacy.${id}`) as HTMLElement;
const choice = (id: string, name: string) =>
    Array.from(row(id).querySelectorAll("button")).find((b) => b.textContent === name) as HTMLButtonElement;
const pressed = (id: string) =>
    Array.from(row(id).querySelectorAll("button")).filter((b) => b.getAttribute("aria-checked") === "true" || b.getAttribute("aria-pressed") === "true" || b.classList.contains("active")).map((b) => b.textContent);

describe("PrivacyGroup", () => {
    beforeEach(() => {
        h.writes.length = 0;
        setSettings({});
    });
    afterEach(cleanup);

    it("has a row for every route and provider, with its default level chosen", () => {
        render(() => <PrivacyGroup />);
        expect(document.querySelectorAll(".setting-row")).toHaveLength(15);
        expect(pressed("openrouter")).toEqual(["Limited"]);
        expect(pressed("bedrock")).toEqual(["Private"]);
        expect(pressed("claude")).toEqual(["Trusted"]);
    });

    it("shows the person's own level", () => {
        setSettings({ "provider:privacy:claude": "limited" });
        render(() => <PrivacyGroup />);
        expect(pressed("claude")).toEqual(["Limited"]);
    });

    it("writes the level a person chooses, and clears the key when they choose the default", () => {
        render(() => <PrivacyGroup />);
        fireEvent.click(choice("dsh", "Trusted"));
        fireEvent.click(choice("dsh", "Limited"));
        expect(h.writes).toEqual(['provider:privacy:dsh="trusted"', "provider:privacy:dsh=null"]);
    });

    it("stores Limited for a harness that takes its route's level when unset, so the choice holds on a route", () => {
        render(() => <PrivacyGroup />);
        for (const id of ["pi", "opencode", "hermes"]) {
            fireEvent.click(choice(id, "Trusted"));
            fireEvent.click(choice(id, "Limited"));
        }
        expect(h.writes).toEqual([
            'provider:privacy:pi="trusted"',
            'provider:privacy:pi="limited"',
            'provider:privacy:opencode="trusted"',
            'provider:privacy:opencode="limited"',
            'provider:privacy:hermes="trusted"',
            'provider:privacy:hermes="limited"',
        ]);
    });

    it("keeps routes and harnesses under their own keys", () => {
        render(() => <PrivacyGroup />);
        fireEvent.click(choice("openrouter", "Private"));
        expect(h.writes).toEqual(['model:privacy:openrouter="private"']);
        expect(screen.getByText("Privacy level")).toBeTruthy();
    });
});
