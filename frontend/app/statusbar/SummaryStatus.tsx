// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { motionAllowed, pulse } from "@/app/motion/primitives";
import { Button } from "@/app/element/ui";
import { openViewForPerson } from "@/app/deeplinks/open-view";
import { createEffect, createMemo, createSignal, For, onCleanup, Show, type Accessor, type JSX } from "solid-js";
import type { Summary } from "./summary";
import { goToSummaryRow } from "./summary-go";
import type { PartId } from "./summary-kinds";
import { endedTip, PART_ICON, partTip, summaryTip } from "./summary-text";
import { SummaryPopover } from "./SummaryPopover";
import { useSummary, type SummaryStatusProps } from "./use-summary";

/** One short highlight on the Vault part when a request arrives, where the Animations setting allows motion. */
function pulseOnNewVaultRequest(summary: Accessor<Summary>, root: () => HTMLElement | undefined): void {
    let seen: Set<string> | undefined;
    createEffect(() => {
        const keys = new Set(summary().parts.find((p) => p.id === "vault")?.rows.map((r) => r.key));
        const fresh = seen !== undefined && [...keys].some((k) => !seen!.has(k));
        seen = keys;
        const el = root()?.querySelector('[data-part="vault"]');
        if (fresh && el && motionAllowed("feedback")) pulse(el, "flash");
    });
}

/** The parts of the item as buttons: one for each count, the asks that ended while nothing waits, and the one badge for a narrow bar. */
function SummaryButtons(props: { summary: Accessor<Summary>; recent: number; hasList: boolean; click: (first?: PartId) => void }): JSX.Element {
    // The badge's label counts the Vault's requests, as the Vault part's does: it is the operator's too while one waits.
    const vaultCount = () => props.summary().parts.find((p) => p.id === "vault")?.count ?? 0;
    const partIds = createMemo(() => props.summary().parts.map((p) => p.id), [] as PartId[], {
        equals: (a, b) => a.length === b.length && a.every((id, i) => id === b[i]),
    });
    return (
        <>
            {/* By part id: the summary is rebuilt on every refresh (every few seconds, and with each agent change), and a button
                drawn anew under a resting pointer left its tip behind, anchored to an element that was gone. */}
            <For each={partIds()}>
                {(id) => {
                    const part = () => props.summary().parts.find((p) => p.id === id);
                    return (
                        <Show when={(part()?.count ?? 0) > 0}>
                            <Button
                                variant="chrome"
                                icon={PART_ICON[id]}
                                class={id === "agents" ? "status-summary__part" : "status-summary__part status-summary__part--waits"}
                                data-part={id}
                                data-tip={partTip(id, part()!.count)}
                                aria-label={partTip(id, part()!.count)}
                                aria-haspopup={props.hasList ? "dialog" : undefined}
                                onClick={() => props.click(id === "agents" ? undefined : id)}
                                data-operator-only={id === "vault" ? "" : undefined}
                                data-operator-item={id === "vault" ? "" : undefined}
                            >
                                <span class="status-summary__count">{part()!.count}</span>
                            </Button>
                        </Show>
                    );
                }}
            </For>
            <Show when={props.recent > 0}>
                <Button
                    variant="chrome"
                    icon="bell-slash"
                    class="status-summary__part status-summary__part--recent"
                    data-part="ended"
                    data-tip={endedTip(props.recent)}
                    aria-label={endedTip(props.recent)}
                    aria-haspopup="dialog"
                    onClick={() => props.click()}
                >
                    <span class="status-summary__count">{props.recent}</span>
                </Button>
            </Show>
            <Show when={props.summary().waiting > 0}>
                <Button
                    variant="chrome"
                    icon="bell"
                    class="status-summary__badge"
                    data-tip={summaryTip(props.summary())}
                    aria-label={summaryTip(props.summary())}
                    aria-haspopup="dialog"
                    onClick={() => props.click()}
                    data-operator-only={vaultCount() > 0 ? "" : undefined}
                    data-operator-item={vaultCount() > 0 ? "" : undefined}
                >
                    <span class="status-summary__count">{props.summary().waiting}</span>
                </Button>
            </Show>
        </>
    );
}

/**
 * Everything that waits on the person, as one item: an icon and a number for agents running, Asks, Browser, Vault, agents
 * signed out or out of quota and Kanban tasks, each hidden while it is zero (docs/specs/SPEC_STATUS_BAR_COMPACT_SUMMARY_AND_VAULT_REQUESTS_2026_11_15.md §2).
 * While anything waits a click opens one list of who, with a button to go to each; with nothing waiting it opens the
 * Swarm. A narrow bar sheds the agents, then the tasks, then all of it but one badge (StatusBar.scss); the item is never
 * dropped while anything waits (`slotDropAt`). The Vault part is operator-only: a widget cannot read or click it.
 */
export function SummaryStatus(props: SummaryStatusProps): JSX.Element {
    const summary = useSummary(props);
    const [open, setOpen] = createSignal<{ first?: PartId } | null>(null);
    let root: HTMLDivElement | undefined;
    // A list to open while something waits, or while an ask that ended is still listed; otherwise the Swarm.
    const hasList = () => summary().waiting > 0 || summary().ended.length > 0;
    // The list is for what waits: with nothing left it is closed for good, so the next request does not open it unasked.
    createEffect(() => {
        if (!hasList()) setOpen(null);
    });
    pulseOnNewVaultRequest(summary, () => root);
    // A narrow bar can hide the item while its list is open; the list has no anchor then and would jump to a corner.
    const watchAnchor = (el: HTMLDivElement) => {
        root = el;
        if (typeof ResizeObserver === "undefined") return;
        const watch = new ResizeObserver(() => {
            if (el.getClientRects().length === 0) setOpen(null);
        });
        watch.observe(el);
        onCleanup(() => watch.disconnect());
    };
    const openSwarm = () => void openViewForPerson("swarm");
    const click = (first?: PartId) => (hasList() ? setOpen(open() && open()!.first === first ? null : { first }) : openSwarm());
    // The asks that ended show in the bar only while nothing waits, so a live ask is not crowded; the list has them either way.
    const recent = () => (summary().waiting === 0 ? summary().ended.length : 0);
    const any = () => summary().parts.some((p) => p.count > 0) || recent() > 0;
    // Whether an ask, a browser wait, a Vault request or an agent held by its account is among the parts: a narrow bar sheds the tasks only while one is left to show
    // (`_summary.scss`); with none, the one badge takes over from the tier that would shed them, so a waiting item never goes blank.
    const core = () => summary().parts.some((p) => p.id !== "agents" && p.id !== "tasks" && p.count > 0);
    return (
        <Show when={any()}>
            <div
                ref={watchAnchor}
                class="status-bar-item status-summary"
                role="group"
                aria-label={summaryTip(summary())}
                data-core={core() ? "" : undefined}
            >
                <SummaryButtons summary={summary} recent={recent()} hasList={hasList()} click={click} />
            </div>
            <Show when={open() && hasList()}>
                <SummaryPopover
                    anchor={root}
                    summary={summary}
                    first={open()!.first}
                    onClose={() => setOpen(null)}
                    onOpenSwarm={openSwarm}
                    go={(row) => void goToSummaryRow(row.click)}
                />
            </Show>
        </Show>
    );
}

SummaryStatus.displayName = "SummaryStatus";
