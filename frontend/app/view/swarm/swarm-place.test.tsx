// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom
// The Swarm's section places (SPEC_DEEP_LINK_FOCUS_2026_11_30.md step 7, D3): read by the pane, shown as a link's place.

import { afterEach, describe, expect, it } from "vitest";

import { claimPaneFocus, focusClaimedAway, focusHeldPlace } from "@/util/link-focus";
import { showSwarmPlace, swarmPlaceElement } from "./swarm-place";

function swarm(withToolbar = true): { filter: HTMLInputElement; supervise: HTMLButtonElement | null; box: HTMLTextAreaElement } {
    document.body.innerHTML = `
        <div data-blockid="sw">
            <input id="sw-dummy-focus" />
            <input class="swarm-filter" data-pane-focus />
            ${withToolbar ? '<div class="swarm-fleet-toolbar"><button><i class="fa-solid fa-user-shield"></i> Mode</button></div>' : ""}
            <div class="swarm-broadcast-dock"><textarea class="swarm-broadcast-input"></textarea></div>
        </div>`;
    return {
        filter: document.querySelector<HTMLInputElement>(".swarm-filter")!,
        supervise: document.querySelector<HTMLButtonElement>(".swarm-fleet-toolbar button"),
        box: document.querySelector<HTMLTextAreaElement>("textarea")!,
    };
}

afterEach(() => {
    document.dispatchEvent(new KeyboardEvent("keydown"));
    document.body.innerHTML = "";
});

describe("the Swarm's section places", () => {
    it("names the fleet's supervise control and the broadcast box", () => {
        const { supervise, box } = swarm();
        expect(swarmPlaceElement(document, "supervisor")).toBe(supervise);
        expect(swarmPlaceElement(document, "broadcast")).toBe(box);
    });

    it("on a person's open, marks the broadcast box and gives it the caret, never the filter", () => {
        const { filter, box } = swarm();
        claimPaneFocus("sw");
        showSwarmPlace("sw", "broadcast", true);
        expect(box.classList.contains("deeplink-place-mark")).toBe(true);
        expect(document.activeElement).toBe(box);
        expect(focusClaimedAway(filter)).toBe(true);
    });

    it("on an agent's open, marks the supervise control and moves no focus until the pane is selected", () => {
        const { supervise } = swarm();
        const before = document.activeElement;
        showSwarmPlace("sw", "supervisor", false);
        expect(supervise?.classList.contains("deeplink-place-mark")).toBe(true);
        expect(document.activeElement).toBe(before);
        expect(focusHeldPlace("sw")).toBe(true);
        expect(document.activeElement).toBe(supervise);
    });

    it("releases the claim when the pane has no such control now", () => {
        const { filter } = swarm(false);
        claimPaneFocus("sw");
        showSwarmPlace("sw", "supervisor", true);
        expect(focusClaimedAway(filter)).toBe(false);
    });
});
