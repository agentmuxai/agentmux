// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The map's lines of "reports to", and the links of the one agent that is pointed at, focused or selected. */

import { createEffect, createMemo, createSignal, For, onCleanup, Show, type Accessor, type JSX } from "solid-js";
import { ByKeyOf } from "@/app/util/by-key";
import { crossRoutes, type CrossRoom } from "./atlas-cross-route";
import { edgePoints, linePath, type Pt } from "./atlas-edge-path";
import type { AtlasEdge, AtlasGraph } from "./atlas-graph";
import { NODE_H, NODE_W, type AtlasLayout } from "./atlas-layout";
import { linkedTo, type Elsewhere } from "./atlas-links";

/** How long the pointer rests on a card, or off every card, before the links change: a pointer on its way over the map changes nothing. */
export const POINT_MS = 120;

export interface AtlasFocus {
    /** The agent whose links are shown; null for none. */
    key: Accessor<string | null>;
    /** It and the agents joined to it by a line. */
    linked: Accessor<ReadonlySet<string>>;
    /** What `key` is to the agent in focus; undefined with none. */
    linkOf: (key: string) => "self" | "linked" | "quiet" | undefined;
    point: (key: string | null) => void;
    /** At once: the card under the pointer no longer counts, until the pointer comes to one again. */
    unpoint: () => void;
    keyboard: (key: string | null) => void;
}

const NOBODY: ReadonlySet<string> = new Set();

/** The agent whose links are shown: pointed at, else focused with the keyboard, else selected. None while `still` is false. */
export function useAtlasFocus(graph: Accessor<AtlasGraph>, selected: Accessor<string | null>, still: Accessor<boolean>): AtlasFocus {
    const [pointed, setPointed] = createSignal<string | null>(null);
    const [focused, setFocused] = createSignal<string | null>(null);
    let rest: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => clearTimeout(rest));
    const shown = createMemo(() => new Set(graph().regions.flatMap((r) => r.shown.map((a) => a.key))));
    // A card that leaves the map under the pointer or the focus sends no event: it must not hold back the next in line.
    createEffect(() => {
        if (pointed() !== null && !shown().has(pointed()!)) setPointed(null);
        if (focused() !== null && !shown().has(focused()!)) setFocused(null);
    });
    const key = createMemo(() => {
        const at = still() ? (pointed() ?? focused() ?? selected()) : null;
        return at !== null && shown().has(at) ? at : null;
    });
    const linked = createMemo(() => (key() === null ? NOBODY : linkedTo(graph(), key()!)));
    return {
        key,
        linked,
        linkOf: (of) => (key() === null ? undefined : of === key() ? "self" : linked().has(of) ? "linked" : "quiet"),
        point: (at) => {
            clearTimeout(rest);
            rest = setTimeout(() => setPointed(at), POINT_MS);
        },
        unpoint: () => {
            clearTimeout(rest);
            setPointed(null);
        },
        keyboard: setFocused,
    };
}

/** A line is its two ends (an agent has one lead, so one line from it to each). */
const edgeKey = (e: Pick<AtlasEdge, "from" | "to">): string => `${e.from}>${e.to}`;
const sameEdge = (a: AtlasEdge, b: AtlasEdge): boolean => a.kind === b.kind;

/** The lines drawn at rest: By machine only those inside one computer's section. */
function linesAtRest(graph: AtlasGraph, elsewhere: Elsewhere): { edges: AtlasEdge[]; also: AtlasEdge[] } {
    const inside = (e: AtlasEdge) => !elsewhere.lines.get(e.from)?.some((l) => edgeKey(l) === edgeKey(e));
    return { edges: graph.edges.filter(inside), also: graph.alsoEdges.filter(inside) };
}

/** The corners of the line `e` inside a section; null when one of its ends is not on the map. */
function pointsOf(e: AtlasEdge, layout: AtlasLayout): Pt[] | null {
    const [from, to] = [layout.nodes.get(e.from), layout.nodes.get(e.to)];
    const wrapped = layout.wrapped.get(e.to) === e.from;
    return from && to ? edgePoints(from, to, wrapped, layout.gaps, wrapped && layout.atRight.has(e.to)) : null;
}

/** The corners of the lines of reports-to that are drawn at rest, for a task's number to keep clear of. */
export function reportLines(graph: AtlasGraph, elsewhere: Elsewhere, layout: AtlasLayout): Pt[][] {
    return linesAtRest(graph, elsewhere).edges.flatMap((e) => {
        const pts = pointsOf(e, layout);
        return pts ? [pts] : [];
    });
}

/** The lines at rest; with an agent in focus, its own stand out. */
export function AtlasEdgeLines(props: { graph: AtlasGraph; elsewhere: Elsewhere; layout: AtlasLayout; focus: string | null }): JSX.Element {
    const lines = createMemo(() => linesAtRest(props.graph, props.elsewhere));
    const line = (edge: Accessor<AtlasEdge>) => {
        const pts = createMemo(() => pointsOf(edge(), props.layout));
        const linked = () => edge().from === props.focus || edge().to === props.focus;
        return (
            <Show when={pts()}>
                <path
                    class="atlas-edge"
                    classList={{
                        "atlas-edge--spawned": edge().kind === "spawned",
                        "atlas-edge--also": edge().kind === "also_lead",
                        "atlas-edge--linked": props.focus !== null && linked(),
                        "atlas-edge--quiet": props.focus !== null && !linked(),
                    }}
                    d={linePath(pts()!)}
                />
            </Show>
        );
    };
    return (
        <svg class="atlas-edges" width={props.layout.width} height={props.layout.height} aria-hidden="true">
            {/* A further lead's long dash first, so the reports-to lines lie over it. Both by the line's ends, not by the edge object: the
                graph is made again on each change and its edges are new objects, which <For> would take for new lines. */}
            <ByKeyOf each={lines().also} keyOf={edgeKey} same={sameEdge}>
                {line}
            </ByKeyOf>
            <ByKeyOf each={lines().edges} keyOf={edgeKey} same={sameEdge}>
                {line}
            </ByKeyOf>
        </svg>
    );
}

const rooms = new WeakMap<AtlasLayout, CrossRoom>();

/** The layout as the routes need it, one for each layout: pointing at another card searches on what the last one worked out. */
function roomOf(layout: AtlasLayout): CrossRoom {
    const { nodes, frames, strip, gaps } = layout;
    const room = rooms.get(layout) ?? { cards: new Map([...nodes].map(([key, p]) => [key, { x: p.x, y: p.y, w: NODE_W, h: p.h ?? NODE_H }] as const)), frames, strip, gaps };
    rooms.set(layout, room);
    return room;
}

/** The lines between the agent in focus and those it is linked to in other computers' sections. Worked out only while it is. */
export function AtlasCrossLines(props: { elsewhere: Elsewhere; layout: AtlasLayout; focus: string }): JSX.Element {
    const routes = createMemo(() => {
        const mine = props.elsewhere.lines.get(props.focus) ?? [];
        if (mine.length === 0) return [];
        const room = roomOf(props.layout);
        const also = new Set(mine.filter((e) => e.kind === "also_lead").map(edgeKey));
        // One lead's lines are found together and share their way. Another lead's keep apart from them: joined, a report reads as the wrong lead's.
        const leads = [...new Set([props.focus, ...mine.map((e) => e.from)])];
        const taken: Pt[][] = [];
        return leads.flatMap((from) => {
            const to = mine.filter((e) => e.from === from).map((e) => e.to);
            const found = [...crossRoutes(from, to, room, taken)];
            taken.push(...found.map(([, pts]) => pts));
            return found.map(([key, pts]) => ({ pts, also: also.has(edgeKey({ from, to: key })) }));
        });
    });
    return (
        <svg class="atlas-edges" width={props.layout.width} height={props.layout.height} aria-hidden="true" data-testid="atlas-cross-lines">
            <For each={routes()}>
                {({ pts, also }) => (
                    <>
                        <path class="atlas-edge atlas-edge--linked" classList={{ "atlas-edge--also": also }} d={linePath(pts)} />
                        <circle class="atlas-edge__end" cx={pts[pts.length - 1].x} cy={pts[pts.length - 1].y} r={3} />
                    </>
                )}
            </For>
        </svg>
    );
}
