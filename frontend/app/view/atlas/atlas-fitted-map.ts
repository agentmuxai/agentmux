// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The layout an Atlas pane draws. While the view is the fitted one, it is `fitMap`'s for the agents and the pane as they
 * are now, made in the same step as the change that asked for it. Once the person has panned or zoomed, the picture they
 * are looking at is kept: a zoom only closes its gaps, and an agent that starts or stops comes or goes in it.
 *
 * What an update changes about an agent (its state, its line) does not make a new layout: only who is drawn, who
 * reports to whom and how tall the cards are do. Under a hand that is panning or zooming nothing moves at all: the
 * agents that came meanwhile are placed when it rests.
 */

import { createEffect, createMemo, createSignal, onCleanup, type Accessor } from "solid-js";
import type { AtlasGraph } from "./atlas-graph";
import { COMPACT_H, fitMap, formMap, MIN_READABLE_K, MIN_SPREAD, type AtlasLayout, type FittedMap, type MapForm, type NodeHeights } from "./atlas-layout";
import type { AtlasLayoutMode } from "./atlas-layout-mode";
import type { AtlasPanZoom } from "./atlas-pan-zoom";

/** How long the cards take to move when agents come or go (atlas.scss `.atlas-world--calm`), and a little more. */
const CALM_MS = 400;
/** A map that has only just opened is put in place at once: there is nothing on show yet to move calmly. */
const OPENING_MS = 500;

/** What of a graph places its nodes, as text: two graphs with the same are drawn at the same places. */
function placesOf(graph: AtlasGraph): string {
    const hosts = graph.regions.map((r) => `${r.key}:${[...r.shown, ...r.orphans].map((n) => n.key).join(",")}`);
    return `${hosts.join("|")}#${graph.edges.map((e) => `${e.from}>${e.to}`).join(",")}`;
}

/** `graph`, the same object for as long as nothing that places a node changes, and for as long as `hold`. */
export function useStandingGraph(graph: Accessor<AtlasGraph>, hold: Accessor<boolean> = () => false): Accessor<AtlasGraph> {
    let places = "";
    return createMemo<AtlasGraph>((standing) => {
        if (standing && hold()) return standing;
        const now = graph();
        const next = placesOf(now);
        if (standing && next === places) return standing;
        places = next;
        return now;
    });
}

export function sameHeights(a: NodeHeights, b: NodeHeights): boolean {
    return a.size === b.size && [...a].every(([key, h]) => b.get(key) === h);
}

export interface AtlasFittedMap {
    layout: Accessor<AtlasLayout>;
    /** The cards say only a state and a name. */
    compact: Accessor<boolean>;
    /** The cards are moving to new places because agents came or went. */
    calm: Accessor<boolean>;
    /** Lays the map out anew for the pane as it is now, and shows all of it. */
    refit: () => void;
}

export function useAtlasFittedMap(opts: {
    /** The graph as `useStandingGraph` gives it. */
    graph: Accessor<AtlasGraph>;
    mode: Accessor<AtlasLayoutMode>;
    heights: Accessor<NodeHeights>;
    zoom: AtlasPanZoom;
}): AtlasFittedMap {
    const { graph, mode, heights, zoom } = opts;
    const [asked, setAsked] = createSignal(0);
    /** The picture on show, and what it was made for: another pane, layout or Refit starts from nothing. */
    let held: MapForm | undefined;
    let madeFor = "";
    const fitted = createMemo<FittedMap & { mode: AtlasLayoutMode; graph: AtlasGraph; heights: NodeHeights }>((standing) => {
        const now = mode();
        if (standing && standing.mode === now && zoom.touched()) return standing;
        const { w, h } = zoom.shape();
        const key = `${now}|${w}x${h}|${asked()}`;
        const of = { mode: now, graph: graph(), heights: heights() };
        const found = fitMap(of.graph, now, { w, h }, of.heights, key === madeFor ? held : undefined);
        madeFor = key;
        held = found.form;
        return { ...found, ...of };
    });
    const compact = createMemo(() => fitted().form.compact && !(zoom.touched() && zoom.scale() >= MIN_READABLE_K));
    const layout = createMemo<AtlasLayout>(() => {
        const { form, layout: whole, mode: shown, ...of } = fitted();
        if (!zoom.touched()) return whole;
        // A drag of the fitted map: the same picture, the same object, so no card looks at its place again.
        const same = of.graph === graph() && of.heights === heights() && zoom.spread() === 1 && compact() === form.compact;
        if (same) return whole;
        return formMap(graph(), shown, form, heights(), Math.max(MIN_SPREAD, form.spread * zoom.spread()), compact());
    });

    const [calm, setCalm] = createSignal(false);
    const opened = performance.now();
    let rest: ReturnType<typeof setTimeout> | undefined;
    createEffect<AtlasGraph | undefined>((before) => {
        const now = graph();
        if (before && before !== now && performance.now() - opened > OPENING_MS) {
            setCalm(true);
            clearTimeout(rest);
            rest = setTimeout(() => setCalm(false), CALM_MS);
        }
        return now;
    });
    onCleanup(() => clearTimeout(rest));

    const refit = () => {
        zoom.measure();
        setAsked((n) => n + 1);
        zoom.fit();
    };
    return { layout, compact, calm, refit };
}

/** The size of a compact card's name in map pixels at scale `k`: 10 px on screen while the card has room for it. */
export function compactNameSize(k: number): number {
    return Math.round(Math.min(COMPACT_H - 7, Math.max(11, 10 / k)) * 10) / 10;
}
