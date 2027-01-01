// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What is on the Atlas map and is not an agent (docs/specs/SPEC_ATLAS_AGENT_MAP_2026_11_13.md §6.4): a container of
 * this machine that no agent uses, as a node among its host's. It opens a card, as an agent's node does; it
 * cannot be selected for a fleet action.
 */

import { CloseButton } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { createMemo, Show, type JSX } from "solid-js";
import { ByKey } from "./atlas-by-key";
import { containerLine } from "./atlas-card-facts";
import type { AtlasGraph, AtlasOrphan } from "./atlas-graph";
import { HostLabel, hostAttrs, onHost } from "./atlas-host-mark";
import type { HostStyle } from "./atlas-hosts";
import { NODE_H, NODE_W, type Placed } from "./atlas-layout";

type Select = (key: string, e: MouseEvent | KeyboardEvent) => void;

/** A node's box and what makes it a button: a click or Enter or Space opens its card. */
function nodeProps(key: string, at: Placed, selected: boolean, onSelect: Select) {
    return {
        role: "button" as const,
        tabindex: "0",
        style: { left: `${at.x}px`, top: `${at.y}px`, width: `${NODE_W}px`, height: `${at.h ?? NODE_H}px` },
        "aria-pressed": selected,
        onClick: (e: MouseEvent) => onSelect(key, e),
        onKeyDown: (e: KeyboardEvent) => {
            if (e.key !== "Enter" && e.key !== " ") return;
            e.preventDefault();
            onSelect(key, e);
        },
    };
}

function OrphanNode(props: {
    orphan: AtlasOrphan;
    at: Placed;
    host: HostStyle | undefined;
    hostShown: boolean;
    selected: boolean;
    onSelect: Select;
}): JSX.Element {
    const o = () => props.orphan;
    return (
        <div
            {...nodeProps(o().key, props.at, props.selected, props.onSelect)}
            class="atlas-node atlas-node--orphan"
            classList={{ "atlas-node--selected": props.selected }}
            data-testid="atlas-orphan"
            data-container={o().state}
            {...hostAttrs(props.host, props.hostShown)}
            aria-label={`${o().name}, ${o().helper ?? t("atlas.orphan.ariaNoAgent")}, ${o().state}${onHost(props.host)}`}
            {...tip(`${o().helper ?? t("atlas.orphan.tipNoAgent")}, ${containerLine(o())}${onHost(props.host)}`)}
        >
            <span class="atlas-node__top">
                <i class="fa-solid fa-box atlas-node__kind" aria-hidden="true" />
                <span class="atlas-node__name">{o().name}</span>
                <Show when={props.hostShown}>
                    <HostLabel style={props.host} />
                </Show>
            </span>
            <span class="atlas-node__sub">{o().helper ?? t("atlas.orphan.noAgent")} · {o().state}</span>
        </div>
    );
}

/** The nodes that are not agents, where the layout put them. */
export function ExtraNodes(props: {
    graph: AtlasGraph;
    nodes: ReadonlyMap<string, Placed>;
    /** Each machine's host, by the machine's key, and whether a node shows it (its section is not the host's). */
    hosts: ReadonlyMap<string, HostStyle>;
    hostShown: boolean;
    selected: string | null;
    onSelect: Select;
}): JSX.Element {
    const orphans = createMemo(() => props.graph.regions.flatMap((r) => r.orphans));
    return (
        <>
            <ByKey each={orphans()}>
                {(orphan, key) => (
                    <Show when={props.nodes.get(key)}>
                        {(at) => (
                            <OrphanNode
                                orphan={orphan()}
                                at={at()}
                                host={props.hosts.get(orphan().machine)}
                                hostShown={props.hostShown}
                                selected={props.selected === key}
                                onSelect={props.onSelect}
                            />
                        )}
                    </Show>
                )}
            </ByKey>
        </>
    );
}

function OrphanRows(props: { orphan: AtlasOrphan }): JSX.Element {
    return (
        <>
            <dt>{t("atlas.card.state")}</dt>
            <dd>{containerLine(props.orphan)}</dd>
            <dt>{t("atlas.card.image")}</dt>
            <dd>{props.orphan.image}</dd>
            <dt>{t("atlas.card.agent")}</dt>
            <dd>{props.orphan.helper ?? t("atlas.orphan.noneUses")}</dd>
        </>
    );
}

/** The card of the selected node when it is not an agent; nothing when `selected` is no such node. */
export function ExtraCard(props: { graph: AtlasGraph; selected: string | null; onClose: () => void }): JSX.Element {
    const orphan = () => props.graph.regions.flatMap((r) => r.orphans).find((o) => o.key === props.selected);
    const name = () => orphan()?.name;
    return (
        <Show when={name()}>
            {(title) => (
                <aside class="atlas-card" data-testid="atlas-card" aria-label={t("atlas.card.aria", { name: title() })}>
                    <header class="atlas-card__head">
                        <i class="fa-solid fa-box atlas-node__kind" aria-hidden="true" />
                        <strong class="atlas-card__name">{title()}</strong>
                        <CloseButton size="sm" onClick={props.onClose} />
                    </header>
                    <dl class="atlas-card__rows">
                        <Show when={orphan()}>{(o) => <OrphanRows orphan={o()} />}</Show>
                    </dl>
                </aside>
            )}
        </Show>
    );
}
