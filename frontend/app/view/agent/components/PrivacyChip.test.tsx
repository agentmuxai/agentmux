// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", async () => {
    const { createSignal } = await import("solid-js");
    const [settings, setSettings] = createSignal<unknown>(undefined);
    return { settingsAtom: settings, __setSettings: setSettings };
});

import * as globalStore from "@/app/store/global";
import { PrivacyChip } from "./PrivacyChip";

const setSettings = (v: unknown) => (globalStore as any).__setSettings(v);
const chip = () => document.querySelector('[data-testid="privacy-chip"]');
const onRoute = (route: string) => ({ "agent:route_model": { route, model: "m" } });

describe("PrivacyChip", () => {
    beforeEach(() => setSettings({}));
    afterEach(cleanup);

    it("says Privacy: limited on an agent whose provider is limited, and names the provider", () => {
        render(() => <PrivacyChip provider="dsh" meta={{}} />);
        expect(chip()?.textContent).toBe("Privacy: limited");
        expect(chip()?.closest("[title]")?.getAttribute("title")).toContain("Its provider: DeepSeek Harness.");
    });

    it("says Privacy: limited on a trusted harness that runs on a limited route, and names the route", () => {
        render(() => <PrivacyChip provider="claude" meta={onRoute("openrouter")} />);
        expect(chip()?.textContent).toBe("Privacy: limited");
        expect(chip()?.closest("[title]")?.getAttribute("title")).toContain("Its model route: OpenRouter models.");
    });

    it("shows nothing for a trusted agent, a private one, or one with no provider", () => {
        render(() => (
            <>
                <PrivacyChip provider="claude" meta={{}} />
                <PrivacyChip provider="pi" meta={onRoute("bedrock")} />
                <PrivacyChip provider={undefined} meta={{}} />
            </>
        ));
        expect(chip()).toBeNull();
    });

    it("follows the person's setting", () => {
        setSettings({ "provider:privacy:dsh": "trusted" });
        render(() => <PrivacyChip provider="dsh" meta={{}} />);
        expect(chip()).toBeNull();
    });
});
