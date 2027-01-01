// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How a host is shown (atlas-hosts.ts): By machine its section's outline and strip wear its colour; By seat a node says
 * its name and has a line in its colour at its foot (atlas-frames.scss), and a legend sets each name beside its line.
 */

import { Show, type JSX } from "solid-js";
import { ByKeyOf, shallowEqual } from "@/app/util/by-key";
import { t } from "@/app/i18n/i18n";
import type { AtlasRegion } from "./atlas-graph";
import { distinctHosts, type HostStyle } from "./atlas-hosts";

/** What marks an element with a host's colour and line (`--atlas-host`, `--atlas-host-line`), when it is to show them. */
export function hostAttrs(style: HostStyle | undefined, shown: boolean): { "data-host-colour"?: number; "data-host-line"?: string } {
    return style && shown ? { "data-host-colour": style.colour + 1, "data-host-line": style.line } : {};
}

/** ", on alpha": the host in words, for a node's accessible name and tooltip. */
export function onHost(style: HostStyle | undefined): string {
    return style ? `, on ${style.name}` : "";
}

/** The host's name on a node, cut with an ellipsis before the node's own name is. */
export function HostLabel(props: { style: HostStyle | undefined }): JSX.Element {
    return (
        <Show when={props.style}>
            {(s) => (
                <span class="atlas-node__host" data-testid="atlas-node-host">
                    {s().name}
                </span>
            )}
        </Show>
    );
}

/** The channel a machine is, when its title names one ("alpha · dev"). */
export function machineChannel(r: Pick<AtlasRegion, "title">): string {
    return r.title.split("·").slice(1).join("·").trim();
}

/** What a machine says about itself, after its host's name: how it was found, its platform, and what is wrong with it. */
export function machineDetail(r: Pick<AtlasRegion, "badge" | "platform" | "stale" | "note" | "cloud" | "title">): string {
    return [machineChannel(r), r.badge, r.platform, r.stale ? "stale" : "", r.note].filter(Boolean).join(" · ");
}

/** The key to the map's lines that need one: the long dash of "also reports to" (a seat's further leads). */
export function AtlasLineKey(): JSX.Element {
    return (
        <ul class="atlas-legend atlas-legend--lines" data-testid="atlas-line-key" aria-label={t("atlas.legend.lines")}>
            <li class="atlas-legend__host">
                <svg class="atlas-legend__line" width="28" height="8" aria-hidden="true">
                    <line class="atlas-edge atlas-edge--also" x1="1" y1="4" x2="27" y2="4" />
                </svg>
                <span class="atlas-legend__name">{t("atlas.legend.alsoReportsTo")}</span>
            </li>
        </ul>
    );
}

/** The keys under the bar: the hosts' rings (with more than one host) and the long dash (while the map draws one). */
export function AtlasKeys(props: {
    ring: boolean;
    styles: ReadonlyMap<string, HostStyle>;
    regions: readonly AtlasRegion[];
    alsoLines: boolean;
}): JSX.Element {
    return (
        <>
            <Show when={props.ring}>
                <AtlasLegend styles={props.styles} regions={props.regions} />
            </Show>
            <Show when={props.alsoLines}>
                <AtlasLineKey />
            </Show>
        </>
    );
}

/** Each host's ring beside its name and what its machines say about themselves. Not drawn for one host. */
export function AtlasLegend(props: { styles: ReadonlyMap<string, HostStyle>; regions: readonly AtlasRegion[] }): JSX.Element {
    const details = (host: HostStyle) =>
        props.regions
            .filter((r) => props.styles.get(r.key)?.id === host.id)
            .map(machineDetail)
            .filter(Boolean)
            .join("; ");
    return (
        <ul class="atlas-legend" data-testid="atlas-legend" aria-label={t("atlas.legend.hosts")}>
            {/* By the host, not by the object: the hosts are made again with every update of any agent. */}
            <ByKeyOf each={distinctHosts(props.styles)} keyOf={(host) => host.id} same={shallowEqual}>
                {(host) => (
                    <li class="atlas-legend__host">
                        <span class="atlas-legend__ring" data-host-colour={host().colour + 1} data-host-line={host().line} aria-hidden="true" />
                        <span class="atlas-legend__name">{host().name}</span>
                        <Show when={details(host())}>
                            {(text) => <span class="atlas-legend__detail">{text()}</span>}
                        </Show>
                    </li>
                )}
            </ByKeyOf>
        </ul>
    );
}
