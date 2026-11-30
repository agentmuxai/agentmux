// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom
// The Swarm's section places (SPEC_DEEP_LINK_FOCUS_2026_11_30.md step 7, D3): read by the pane, shown as a link's place.

import { createRoot, createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";

import { claimPaneFocus, focusClaimedAway, focusHeldPlace } from "@/util/link-focus";
import { showSwarmPlace, swarmPlaceElement, watchSwarmPlace } from "./swarm-place";

function swarm(withToolbar = true): { filter: HTMLInputElement; supervise: HTMLButtonElement | null; box: HTMLTextAreaElement } {
    document.body.innerHTML = `
        <div data-blockid="sw">
            <input id="sw-dummy-focus" />
            <input class="swarm-filter" data-pane-focus />
            ${withToolbar ? '<div class="swarm-fleet-toolbar"><button data-swarm-place="supervisor"><i class="fa-solid fa-user-shield"></i> Mode</button></div>' : ""}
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

    it("names Select all for the supervisor while nothing is selected (the Mode control shows only with a selection)", () => {
        swarm(false);
        // An agent's row has a supervisor chip with the toolbar's icon: not the place.
        document.querySelector("[data-blockid]")!.insertAdjacentHTML(
            "beforeend",
            '<div class="swarm-agent-row"><button class="supervisor-chip"><i class="fa-solid fa-user-shield"></i></button></div><div class="swarm-select-toggle"><button class="swarm-select-toggle__btn">Select all</button></div>'
        );
        const selectAll = document.querySelector<HTMLElement>(".swarm-select-toggle__btn");
        expect(swarmPlaceElement(document, "supervisor")).toBe(selectAll);
        claimPaneFocus("sw");
        showSwarmPlace("sw", "supervisor", true);
        expect(selectAll?.classList.contains("deeplink-place-mark")).toBe(true);
        expect(document.activeElement).toBe(selectAll);
    });

    it("waits for a new pane to draw the place, while the link's claim lasts", async () => {
        document.body.innerHTML = `<div data-blockid="sw"><input id="sw-dummy-focus" /><input class="swarm-filter" data-pane-focus /></div>`;
        claimPaneFocus("sw");
        const [meta, setMeta] = createSignal<Record<string, unknown>>({ "swarm:section": "broadcast", "deeplink:focus": true });
        const ctx = { blockId: "sw", meta: () => meta() as MetaType, setMeta: async (patch: Record<string, unknown>) => void setMeta({ ...meta(), ...patch }) };
        const dispose = createRoot((d) => {
            watchSwarmPlace(ctx as unknown as PaneTabHostContext);
            return d;
        });
        const frames = (n: number) => new Promise<void>((r) => (n <= 0 ? r() : requestAnimationFrame(() => void frames(n - 1).then(r))));
        await frames(5);
        expect(meta()["swarm:section"]).toBeNull();
        document.querySelector("[data-blockid]")!.insertAdjacentHTML("beforeend", '<div class="swarm-broadcast-dock"><textarea></textarea></div>');
        await frames(3);
        const box = document.querySelector("textarea")!;
        expect(box.classList.contains("deeplink-place-mark")).toBe(true);
        expect(document.activeElement).toBe(box);
        dispose();
    });

    it("clears a section saved by an older build, with no link, without a mark", async () => {
        swarm();
        const [meta, setMeta] = createSignal<Record<string, unknown>>({ "swarm:section": "broadcast" });
        const ctx = { blockId: "sw", meta: () => meta() as MetaType, setMeta: async (patch: Record<string, unknown>) => void setMeta({ ...meta(), ...patch }) };
        const dispose = createRoot((d) => {
            watchSwarmPlace(ctx as unknown as PaneTabHostContext);
            return d;
        });
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        expect(meta()["swarm:section"]).toBeNull();
        expect(document.querySelector(".deeplink-place-mark")).toBeNull();
        dispose();
    });

    it("releases the claim when the pane has no such control now", () => {
        const { filter } = swarm(false);
        claimPaneFocus("sw");
        showSwarmPlace("sw", "supervisor", true);
        expect(focusClaimedAway(filter)).toBe(false);
    });
});
