// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The rows over the Atlas's map: the Swarm filter, the layout toggle, Select, zoom and refit, and under them the key
 * to the hosts' rings and to the lines. In a small pane they fold (atlas-fold.ts). The controls stay the same elements
 * when they do, so the one that has the focus keeps it, and each keeps its name for a screen reader.
 */

import { Button, IconButton, SegmentedControl, type SegmentedOption } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { focusWhenRendered } from "@/util/focusutil";
import { createEffect, createUniqueId, on, Show, type JSX } from "solid-js";
import { SwarmFilterBar } from "../swarm/swarm-filter-bar";
import type { AtlasFold } from "./atlas-fold";
import { AtlasKeys } from "./atlas-host-mark";
import { distinctHosts, type HostStyle } from "./atlas-hosts";
import { ATLAS_LAYOUT_META, type AtlasLayoutMode } from "./atlas-layout-mode";
import type { AtlasData } from "./atlas-model";
import type { AtlasPanZoom } from "./atlas-pan-zoom";

/** The two layouts, as icons while `folded`. Made once, with what changes read as it is asked for: the buttons stay. */
function layoutOptions(folded: () => boolean): SegmentedOption<AtlasLayoutMode>[] {
    const option = (value: AtlasLayoutMode, icon: string, label: () => string, about: () => string): SegmentedOption<AtlasLayoutMode> => ({
        value,
        get label() {
            return label();
        },
        get icon() {
            return folded() ? icon : undefined;
        },
        get iconOnly() {
            return folded();
        },
        get title() {
            return folded() ? undefined : about();
        },
        get tip() {
            return folded() ? label() : undefined;
        },
    });
    return [
        option("machine", "computer", () => t("atlas.layout.machine"), () => t("atlas.layout.machineTip")),
        option("seat", "sitemap", () => t("atlas.layout.seat"), () => t("atlas.layout.seatTip")),
    ];
}

export interface AtlasTopProps {
    data: AtlasData;
    ctx: PaneTabHostContext;
    fold: AtlasFold;
    mode: AtlasLayoutMode;
    zoom: AtlasPanZoom;
    selecting: boolean;
    onSelecting: (on: boolean) => void;
    onRefit: () => void;
    /** Rings are drawn (more than one host), and each host's. */
    ring: boolean;
    hosts: ReadonlyMap<string, HostStyle>;
}

/** The search in a folded bar: a button that opens the field, which closes again when it is left empty. */
function AtlasSearch(props: { filter: AtlasData["swarm"]["filter"]; fold: AtlasFold }): JSX.Element {
    const { fold } = props;
    let field!: HTMLDivElement;
    let opener: HTMLSpanElement | undefined;
    const open = () => {
        fold.setSearch(true);
        focusWhenRendered(() => field.querySelector("input"));
    };
    // The pane grew while its search button had the focus: the field that takes the button's place has it now.
    createEffect(on(fold.folded, (folded, before) => {
        if (before && !folded && opener?.contains(document.activeElement)) open();
    }));
    return (
        <>
            <span class="atlas-bar__opener" ref={opener} hidden={fold.search()}>
                <IconButton icon="magnifying-glass" label={t("atlas.search.open")} density="compact" onClick={open} />
            </span>
            <div
                class="atlas-bar__search"
                hidden={!fold.search()}
                ref={field}
                // Focused, it stays open, also when the pane shrinks under it.
                onFocusIn={() => fold.setSearch(true)}
                onFocusOut={(e) => {
                    if (!field.contains(e.relatedTarget as Node | null)) fold.setSearch(false);
                }}
                onKeyDown={(e) => {
                    // The first Escape clears the text; the next leaves the field, which is gone then: back to its button.
                    if (e.key !== "Escape" || e.defaultPrevented || !fold.folded()) return;
                    fold.setSearch(false);
                    opener?.querySelector("button")?.focus();
                }}
            >
                <SwarmFilterBar filter={props.filter} />
            </div>
        </>
    );
}

export function AtlasTop(props: AtlasTopProps): JSX.Element {
    const { fold } = props;
    const keysId = createUniqueId();
    const options = layoutOptions(fold.folded);
    const regions = () => props.data.graph().regions;
    const wrong = () => regions().some((r) => r.note || r.stale);
    const hostCount = () => distinctHosts(props.hosts).length;
    const hostsName = () => t(wrong() ? "atlas.legend.openWrong" : "atlas.legend.open", { n: String(hostCount()) });
    /** Where there is no room for the words: the number, or the warning by itself. The button's name and tip say all of it. */
    const hostsText = () => (!fold.tight() ? t("atlas.legend.open", { n: String(hostCount()) }) : wrong() ? undefined : String(hostCount()));
    let bar!: HTMLDivElement;
    let hostsButton: HTMLSpanElement | undefined;
    // The pane grew while the hosts' button had the focus: it goes to the control before it, not to nothing.
    createEffect(on(fold.folded, (folded, before) => {
        if (before && !folded && hostsButton?.contains(document.activeElement)) focusWhenRendered(() => bar.querySelector<HTMLElement>('[role="radio"][tabindex="0"]'));
    }));
    return (
        <>
            <div class="atlas-bar" ref={bar} classList={{ "atlas-bar--folded": fold.folded(), "atlas-bar--tight": fold.tight() }}>
                <AtlasSearch filter={props.data.swarm.filter} fold={fold} />
                <SegmentedControl<AtlasLayoutMode>
                    density="compact"
                    ariaLabel={t("atlas.layout.aria")}
                    options={options}
                    value={props.mode}
                    onChange={(v) => void props.ctx.setMeta({ [ATLAS_LAYOUT_META]: v === "seat" ? "seat" : null })}
                />
                <Show when={props.ring}>
                    <span class="atlas-bar__hosts" ref={hostsButton} hidden={!fold.folded()}>
                        <Button
                            tone="quiet"
                            density="compact"
                            // Folded, the key can't say that a machine's report is old: the button does.
                            icon={wrong() ? "triangle-exclamation" : undefined}
                            aria-label={wrong() || fold.tight() ? hostsName() : undefined}
                            data-hover-tip={fold.tight() ? hostsName() : undefined}
                            aria-expanded={fold.keys()}
                            aria-controls={keysId}
                            onClick={() => fold.setKeys(!fold.keys())}
                        >
                            {hostsText()}
                        </Button>
                    </span>
                </Show>
                <IconButton
                    icon="object-group"
                    label={props.selecting ? t("atlas.select.on") : t("atlas.select.off")}
                    density="compact"
                    pressed={props.selecting}
                    onClick={() => props.onSelecting(!props.selecting)}
                />
                <IconButton icon="magnifying-glass-minus" label={t("atlas.zoom.out")} density="compact" onClick={() => props.zoom.zoomBy(1 / 1.25)} />
                <IconButton icon="magnifying-glass-plus" label={t("atlas.zoom.in")} density="compact" onClick={() => props.zoom.zoomBy(1.25)} />
                <IconButton icon="rotate-right" label={t("atlas.refit")} density="compact" onClick={props.onRefit} />
            </div>
            {/* The keys: each host's ring beside its name, and the long dash of a further lead; a row only when there is something to explain. */}
            <div id={keysId} hidden={props.ring && !fold.keys()}>
                <AtlasKeys ring={props.ring} styles={props.hosts} regions={regions()} alsoLines={props.data.graph().alsoEdges.length > 0} />
            </div>
        </>
    );
}
