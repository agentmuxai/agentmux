// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The outlined section round the agents of one computer (By machine) or of one lead (By seat), and what its strip says. */

import { createMemo, Show, type JSX } from "solid-js";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { ByKey } from "./atlas-by-key";
import type { AtlasAgent, AtlasGraph, AtlasRegion, AtlasState } from "./atlas-graph";
import { hostAttrs, machineChannel, machineDetail } from "./atlas-host-mark";
import type { HostStyle } from "./atlas-hosts";
import type { AtlasLayout, FrameBox } from "./atlas-layout";

/** What an agent's state asks of the person: nothing (it works, or is idle), an answer, or a look at what stopped it. */
export type StateKind = "working" | "waiting" | "stuck" | "idle";

export function kindOf(state: AtlasState): StateKind {
    if (state === "working" || state === "waiting" || state === "idle") return state;
    return state === "stopped" ? "idle" : "stuck";
}

/** The state in a word or two, for the card's first line. An idle agent says nothing. */
export function stateWord(state: AtlasState): string {
    if (state === "idle" || state === "stopped") return "";
    return {
        working: t("atlas.word.working"),
        waiting: t("atlas.word.waiting"),
        error: t("atlas.word.error"),
        limited: t("atlas.word.limited"),
        signed_out: t("atlas.word.signedOut"),
    }[state];
}

/** The state as a shape, so it is never said by colour alone: a dot, a ring, an exclamation mark, a triangle. */
export function StateMark(props: { kind: StateKind }): JSX.Element {
    const icon = () => ({ waiting: "fa-circle-exclamation", stuck: "fa-triangle-exclamation" })[props.kind as string];
    return (
        <Show when={icon()} fallback={<span class={`atlas-mark atlas-mark--${props.kind}`} aria-hidden="true" />}>
            {(name) => <i class={`atlas-mark atlas-mark--${props.kind} fa-solid ${name()}`} aria-hidden="true" />}
        </Show>
    );
}

const COUNTED = ["waiting", "stuck", "working", "idle"] as const;

function countWord(kind: StateKind, n: number): string {
    return {
        waiting: n === 1 ? t("atlas.count.waitingOne") : t("atlas.count.waiting"),
        stuck: t("atlas.count.stuck"),
        working: t("atlas.count.working"),
        idle: t("atlas.count.idle"),
    }[kind];
}

interface FrameSays {
    title: string;
    detail: string;
    agents: readonly AtlasAgent[];
    /** All a computer says of itself, for the strip's tooltip. */
    about: string;
    /** Its last report is old; or something else is wrong with it, which the tooltip says. */
    trouble: "stale" | "note" | null;
    host?: HostStyle;
}

function computerSays(region: AtlasRegion, host: HostStyle | undefined): FrameSays {
    const runs = [machineChannel(region), region.platform, region.version].filter(Boolean).join(" ");
    return {
        title: host?.name ?? region.title,
        detail: [runs, region.stale ? t("atlas.frame.stale") : "", region.note].filter(Boolean).join(" · "),
        agents: region.shown,
        about: [machineDetail(region), region.version].filter(Boolean).join(" · "),
        trouble: region.stale ? "stale" : region.note ? "note" : null,
        host,
    };
}

function leadSays(members: readonly AtlasAgent[]): FrameSays {
    const [lead, ...team] = members;
    const field = lead?.seat?.qualifier;
    const detail = field ? t("atlas.frame.leads", { name: lead.name, n: String(team.length) }) : t("atlas.frame.leadsN", { n: String(team.length) });
    return { title: field || (lead?.name ?? ""), detail, agents: members, about: "", trouble: null };
}

function Frame(props: { box: FrameBox; strip: number; says: FrameSays; compact: boolean; quiet: boolean }): JSX.Element {
    const counts = createMemo(() => {
        const n = { waiting: 0, stuck: 0, working: 0, idle: 0 };
        for (const a of props.says.agents) n[kindOf(a.state)]++;
        return COUNTED.filter((kind) => n[kind] > 0).map((key) => ({ key, n: n[key] }));
    });
    const label = () => [props.says.title, props.says.about || props.says.detail, ...counts().map((c) => `${c.n} ${countWord(c.key, c.n)}`)].filter(Boolean).join(", ");
    return (
        <div
            role="group"
            aria-label={label()}
            class="atlas-frame"
            classList={{ "atlas-frame--compact": props.compact, "atlas-frame--quiet": props.quiet }}
            {...hostAttrs(props.says.host, true)}
            data-testid="atlas-frame"
            style={{ left: `${props.box.x}px`, top: `${props.box.y}px`, width: `${props.box.w}px`, height: `${props.box.h}px` }}
        >
            <div class="atlas-frame__head" style={{ height: `${props.strip}px` }} {...tip(props.says.about)}>
                <span class="atlas-frame__title">
                    <span class="atlas-frame__name">{props.says.title}</span>
                    <span class="atlas-frame__detail">{props.says.detail}</span>
                </span>
                <span class="atlas-frame__counts">
                    <Show when={props.says.trouble}>
                        {(kind) => <i class={`fa-solid ${kind() === "stale" ? "fa-clock" : "fa-circle-info"} atlas-frame__trouble`} aria-hidden="true" />}
                    </Show>
                    <ByKey each={counts()}>
                        {(count, key) => (
                            <span class={`atlas-frame__count atlas-frame__count--${key}`}>
                                <StateMark kind={key as StateKind} />
                                {count().n}
                                <span class="atlas-frame__word">{countWord(key as StateKind, count().n)}</span>
                            </span>
                        )}
                    </ByKey>
                </span>
            </div>
        </div>
    );
}

export function AtlasFrames(props: {
    graph: AtlasGraph;
    layout: AtlasLayout;
    hosts: ReadonlyMap<string, HostStyle>;
    compact: boolean;
    /** An agent is in focus, and neither it nor one it is linked to is in the section `key`. */
    quiet: (key: string) => boolean;
}): JSX.Element {
    const agents = createMemo(() => new Map(props.graph.regions.flatMap((r) => r.shown).map((a) => [a.key, a] as const)));
    const says = (box: FrameBox): FrameSays => {
        const region = box.members ? undefined : props.graph.regions.find((r) => r.key === box.key);
        return region ? computerSays(region, props.hosts.get(region.key)) : leadSays((box.members ?? []).flatMap((k) => agents().get(k) ?? []));
    };
    return (
        <ByKey each={props.layout.frames}>
            {(box, key) => <Frame box={box()} strip={props.layout.strip} says={says(box())} compact={props.compact} quiet={props.quiet(key)} />}
        </ByKey>
    );
}
