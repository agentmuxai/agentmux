// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What a drag of the map runs: one style of one element a frame, whatever the number of cards. */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createRenderEffect, createSignal } from "solid-js";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const seen = vi.hoisted(() => ({ scale: 0 }));
// Every card's icon goes by the map's scale: here it counts how often it is asked to look at it again.
vi.mock("./atlas-agent-icon", () => ({
    MIN_BADGE_SCALE: 0.6,
    AtlasAgentIcon: (props: { scale?: number }) => {
        createRenderEffect(() => {
            void props.scale;
            seen.scale++;
        });
        return null;
    },
}));

import { buildAtlasGraph, type AtlasAgent, type AtlasMachine } from "./atlas-graph";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import type { AtlasData } from "./atlas-model";
import { AtlasView } from "./atlas-view";

const CARDS = 30;
const machine: AtlasMachine = { key: "local", title: "desk", badge: "this machine", platform: null, stale: false, seenAtMs: null };
const agents = Array.from(
    { length: CARDS },
    (_, i) => ({ key: `local/${i}`, name: `A${i}`, state: "idle", line: null, machine: "local", agentId: `id-${i}`, seat: null, blockId: null, remote: false, stale: false }) as unknown as AtlasAgent
);

/** The frames the page has asked for; `frame` draws them. */
let asked: (() => void)[] = [];
const frame = () => asked.splice(0).forEach((run) => run());

beforeEach(() => {
    asked = [];
    seen.scale = 0;
    vi.stubGlobal("requestAnimationFrame", (run: () => void) => asked.push(run));
    vi.stubGlobal("cancelAnimationFrame", () => (asked = []));
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1200);
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(700);
    HTMLElement.prototype.setPointerCapture ??= () => {};
});
afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

function open() {
    const [selected] = createSignal(new Set<string>());
    const [live, setLive] = createSignal(agents);
    const nop = () => {};
    const data = {
        graph: () => buildAtlasGraph([machine], live()),
        model: { selectedBlockIdsAtom: selected, otherInstancesAtom: () => null, fleetActionInFlightAtom: () => false, lastFleetResultAtom: () => null, fleetTargets: () => new Map(), setManySelected: nop, toggleSelected: nop, selectAll: nop, clearSelection: nop },
        swarm: { tree: () => [], shownSelectableKeys: () => [], filter: { text: () => "", setText: nop, clear: nop, query: () => ({ words: [], scope: "both" }), shown: () => null, stopped: () => [], counts: () => ({ shown: 0, total: 0 }) } },
        agents: () => new Map(live().map((a) => [a.key, a])),
        machines: () => new Map([[machine.key, machine]]),
        flows: () => [],
        cloudUnavailable: () => false,
    } as unknown as AtlasData;
    const ctx = { meta: () => ({}), setMeta: async () => {}, visibility: () => "active" } as unknown as PaneTabHostContext;
    const { container, getByTestId, getByRole } = render(() => <AtlasView data={data} ctx={ctx} />);
    const viewport = getByTestId("atlas-viewport");
    const world = container.querySelector<HTMLElement>(".atlas-pan")!;
    const at = (x: number, y: number) => ({ button: 0, buttons: 1, pointerId: 1, clientX: x, clientY: y });
    return {
        world,
        cards: () => container.querySelectorAll(".atlas-node").length,
        press: () => fireEvent.pointerDown(viewport, at(100, 100)),
        move: (x: number, y: number) => fireEvent.pointerMove(viewport, at(x, y)),
        release: (x: number, y: number) => fireEvent.pointerUp(viewport, at(x, y)),
        root: container,
        leave: () => setLive((all) => all.slice(1)),
        zoomIn: () => fireEvent.click(getByRole("button", { name: "Zoom in" })),
        places: () => [...container.querySelectorAll<HTMLElement>(".atlas-node")].map((n) => `${n.style.left} ${n.style.top}`),
        gliding: () => world.classList.contains("atlas-pan--calm") && !!container.querySelector(".atlas-world--calm"),
    };
}

const shift = (el: HTMLElement): [number, number] => {
    const m = /translate\(([-\d.]+)px, ([-\d.]+)px\)/.exec(el.style.transform)!;
    return [Number(m[1]), Number(m[2])];
};

describe("a drag of the map", () => {
    it("changes one style of one element at each step, and no card looks at anything again", async () => {
        const map = open();
        expect(map.cards()).toBe(CARDS);
        const before = seen.scale;
        expect(before).toBeGreaterThanOrEqual(CARDS);
        const changed: MutationRecord[] = [];
        const watch = new MutationObserver((records) => changed.push(...records));
        map.press();
        watch.observe(map.root, { subtree: true, childList: true, attributes: true, characterData: true });
        for (let i = 1; i <= 10; i++) {
            map.move(100 + i * 5, 100 + i * 3);
            frame();
        }
        await Promise.resolve();
        watch.disconnect();
        expect(seen.scale - before).toBe(0);
        expect(new Set(changed.map((m) => m.target))).toEqual(new Set([map.world]));
        expect(changed.filter((m) => m.attributeName === "style")).toHaveLength(10);
        // The other change is the class that gives the map its layer, once.
        expect(changed.filter((m) => m.attributeName !== "style").map((m) => m.attributeName)).toEqual(["class"]);
        map.release(150, 130);
    });

    it("moves once a frame, to where the pointer last was", () => {
        const map = open();
        const [x, y] = shift(map.world);
        map.press();
        for (let i = 1; i <= 8; i++) map.move(100 + i, 100 + i);
        expect(shift(map.world)).toEqual([x, y]);
        expect(asked).toHaveLength(1);
        frame();
        expect(shift(map.world)).toEqual([x + 8, y + 8]);
        map.release(108, 108);
    });

    it("ends where it was let go, also when that comes before the next frame", () => {
        const map = open();
        const [x, y] = shift(map.world);
        map.press();
        map.move(160, 140);
        map.release(160, 140);
        expect(shift(map.world)).toEqual([x + 60, y + 40]);
        frame();
        expect(shift(map.world)).toEqual([x + 60, y + 40]);
    });

    it("keeps the map on whole pixels of the screen, before, while and after it is dragged", () => {
        vi.stubGlobal("devicePixelRatio", 1.25);
        const map = open();
        map.zoomIn();
        const whole = () => {
            for (const v of shift(map.world)) expect(Math.abs(v * 1.25 - Math.round(v * 1.25))).toBeLessThan(1e-6);
        };
        whole();
        const [x] = shift(map.world);
        map.press();
        for (const to of [101, 103, 118]) {
            map.move(to, 107);
            frame();
            whole();
        }
        map.release(118, 107);
        whole();
        expect(Math.abs(shift(map.world)[0] - x - 18)).toBeLessThanOrEqual(0.8);
    });

    it("gives the map a layer of its own from the first step to the release, and not for a click", () => {
        const map = open();
        const layered = () => map.world.classList.contains("atlas-pan--panning");
        map.press();
        expect(layered()).toBe(false);
        map.release(100, 100);
        expect(layered()).toBe(false);
        map.press();
        map.move(120, 120);
        frame();
        expect(layered()).toBe(true);
        map.release(120, 120);
        expect(layered()).toBe(false);
        const scss = readFileSync(join(__dirname, "atlas.scss"), "utf8");
        expect(/\.atlas-pan--panning \{\s*will-change: transform;/.test(scss)).toBe(true);
        // The layer itself is never scaled, and paints something of its own (atlas.scss says why).
        expect(map.world.style.transform).not.toContain("scale");
        expect(/\.atlas-pan--panning \{[^}]*background: rgb\(0 0 0 \/ 0\.002\);/.test(scss)).toBe(true);
    });
});

describe("agents that come or go in a view the person has set", () => {
    beforeEach(() => void vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] }));
    afterEach(() => void vi.useRealTimers());

    it("move the cards to their new places, and do not make them jump", () => {
        const map = open();
        vi.advanceTimersByTime(600);
        map.zoomIn();
        expect(map.gliding()).toBe(false);
        map.leave();
        expect(map.gliding()).toBe(true);
        vi.advanceTimersByTime(500);
        expect(map.gliding()).toBe(false);
    });

    it("move no other card under a hand, and glide when it lets go; the next drag is under the pointer at once", () => {
        const map = open();
        vi.advanceTimersByTime(600);
        map.press();
        map.move(160, 140);
        frame();
        const before = map.places().slice(1);
        map.leave();
        expect(map.places()).toEqual(before);
        expect(map.gliding()).toBe(false);
        map.release(160, 140);
        expect(map.places()).not.toEqual(before);
        expect(map.gliding()).toBe(true);
        map.press();
        expect(map.gliding()).toBe(false);
    });
});
