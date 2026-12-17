// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// One collapsible group of the compact Dreams tab (Passes, History dream, Metrics). Its body mounts the first time it
// opens and then stays mounted while folded, so a group keeps its loaded data and open rows.

import { Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui";
import { tip } from "@/app/element/tip";

export function DreamsGroup(props: {
    id: string;
    label: string;
    /** A one-sentence hover description of what the group holds. */
    description?: string;
    count?: number;
    open: boolean;
    mounted: boolean;
    onToggle: () => void;
    children: () => JSX.Element;
}): JSX.Element {
    return (
        <section class="dreams-group" classList={{ "is-open": props.open }} data-group={props.id} aria-label={props.label}>
            <div class="dreams-group-head">
                <Button
                    density="compact"
                    tone="quiet"
                    icon={props.open ? "chevron-down" : "chevron-right"}
                    class="dreams-group-toggle"
                    aria-expanded={props.open}
                    onClick={props.onToggle}
                    {...tip(props.description)}
                >
                    <span class="dreams-group-label">{props.label}</span>
                    <Show when={props.count !== undefined}>
                        <span class="dreams-group-count">{props.count}</span>
                    </Show>
                </Button>
            </div>
            <div class="dreams-group-body" hidden={!props.open}>
                <Show when={props.mounted}>{props.children()}</Show>
            </div>
        </section>
    );
}

DreamsGroup.displayName = "DreamsGroup";
