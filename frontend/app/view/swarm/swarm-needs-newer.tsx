// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The computers this AgentMux cannot read because a newer one wrote their record: told apart from the agents (they have
// none), so a computer that is there is not taken for one that is missing.

import { t } from "@/app/i18n/i18n";
import { For, Show, createMemo, type Accessor, type JSX } from "solid-js";
import { Tag } from "@/app/element/ui/Tag";
import { newerHostNotes, seenAgo, type SwarmOtherInstances } from "./swarm-remote";

/** The empty state is a line, not a pane-high placeholder, when something follows it in the list: other instances' agents or a computer that needs a newer AgentMux. */
export function emptyStateVariant(remoteAgents: number, newerHosts: number): "inline" | "fill" {
    return remoteAgents > 0 || newerHosts > 0 ? "inline" : "fill";
}

/** Shown even when nothing else is listed, and apart from the agent rows. */
export function NeedsNewerNotes(props: { data: Accessor<SwarmOtherInstances | null | undefined> }): JSX.Element {
    const notes = createMemo(() => newerHostNotes(props.data()));
    return (
        <Show when={notes().length > 0}>
            <div class="swarm-needs-newer" role="list" aria-label={t("swarm.needsNewer.list")}>
                <For each={notes()}>
                    {(note) => (
                        <div class="swarm-needs-newer__row" classList={{ "swarm-needs-newer__row--stale": note.stale }} role="listitem">
                            <span class="swarm-needs-newer__name">{note.host}</span>
                            <span>{note.version ? t("swarm.needsNewer.version", { version: note.version }) : t("swarm.needsNewer.unknown")}</span>
                            <Show when={note.channel}>
                                <Tag size="xs">{note.channel}</Tag>
                            </Show>
                            <Show when={note.platform}>
                                <Tag size="xs">{note.platform}</Tag>
                            </Show>
                            <Show when={note.stale}>
                                <span>{seenAgo(note.seenAtMs, Date.now())}</span>
                            </Show>
                        </div>
                    )}
                </For>
            </div>
        </Show>
    );
}
