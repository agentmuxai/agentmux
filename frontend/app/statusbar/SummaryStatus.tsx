// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { motionAllowed, pulse } from "@/app/motion/primitives";
import { Button } from "@/app/element/ui";
import { openViewForPerson } from "@/app/deeplinks/open-view";
import { createEffect, createSignal, For, onCleanup, Show, type Accessor, type JSX } from "solid-js";
import { AgentsPanel } from "./AgentsPanel";
import type { Summary } from "./summary";
import { goToSummaryRow } from "./summary-go";
import type { PartId } from "./summary-kinds";
import { endedTip, PART_ICON, partTip } from "./summary-text";
import { SummaryPopover, type PanelPart } from "./SummaryPopover";
import { useSummary, type SummaryStatusProps } from "./use-summary";

/** One short highlight on the Vault item when a request arrives, where the Animations setting allows motion. */
function pulseOnNewVaultRequest(summary: Accessor<Summary>, root: () => HTMLElement | undefined): void {
    let seen: Set<string> | undefined;
    createEffect(() => {
        const keys = new Set(summary().parts.find((part) => part.id === "vault")?.rows.map((row) => row.key));
        const fresh = seen !== undefined && [...keys].some((key) => !seen!.has(key));
        seen = keys;
        const el = root()?.querySelector('[data-part="vault"]');
        if (fresh && el && motionAllowed("feedback")) pulse(el, "flash");
    });
}

export type BarPart = PartId | "ended";

const PARTS: readonly BarPart[] = ["agents", "asks", "browser", "vault", "signedout", "quota", "held", "tasks", "ended"];

function partCount(summary: Summary, part: BarPart): number {
    if (part === "ended") return summary.ended.length;
    return summary.parts.find((item) => item.id === part)?.count ?? 0;
}

/** One status-bar item: its icon, its count, and the panel for that part alone. */
function SummaryPartView(props: { summary: Accessor<Summary>; part: BarPart }): JSX.Element {
    const [open, setOpen] = createSignal(false);
    let root: HTMLDivElement | undefined;
    const count = () => partCount(props.summary(), props.part);
    const shown = () => props.part === "agents" || count() > 0;
    const tip = () => (props.part === "ended" ? endedTip(count()) : partTip(props.part, count()));
    const icon = () => (props.part === "ended" ? "bell-slash" : PART_ICON[props.part]);
    pulseOnNewVaultRequest(props.summary, () => root);
    createEffect(() => {
        if (!shown()) setOpen(false);
    });
    const watchAnchor = (el: HTMLDivElement) => {
        root = el;
        if (typeof ResizeObserver === "undefined") return;
        const watch = new ResizeObserver(() => {
            if (el.getClientRects().length === 0) setOpen(false);
        });
        watch.observe(el);
        onCleanup(() => watch.disconnect());
    };
    const openSwarm = () => void openViewForPerson("swarm");
    const panel = () => (props.part === "agents" ? "agents" : (props.part as PanelPart));
    return (
        <Show when={shown()}>
            <div ref={watchAnchor} class="status-bar-item status-summary">
                <Button
                    variant="chrome"
                    icon={icon()}
                    class={props.part === "agents" ? "status-summary__part" : props.part === "ended" ? "status-summary__part status-summary__part--recent" : "status-summary__part status-summary__part--waits"}
                    data-part={props.part}
                    data-tip={tip()}
                    aria-label={tip()}
                    aria-haspopup="dialog"
                    onClick={() => setOpen((value) => !value)}
                    data-operator-only={props.part === "vault" ? "" : undefined}
                    data-operator-item={props.part === "vault" ? "" : undefined}
                >
                    <span class="status-summary__count sb" data-field="summary">
                        <span class="sb-n">{count()}</span>
                    </span>
                </Button>
            </div>
            <Show when={open()}>
                <Show
                    when={panel() === "agents"}
                    fallback={
                        <SummaryPopover
                            anchor={root}
                            summary={props.summary}
                            part={panel() as PanelPart}
                            onClose={() => setOpen(false)}
                            go={(row) => void goToSummaryRow(row.click)}
                        />
                    }
                >
                    <AgentsPanel
                        anchor={root}
                        rows={props.summary().roster}
                        onClose={() => setOpen(false)}
                        onOpenSwarm={openSwarm}
                        go={(click) => void goToSummaryRow(click)}
                    />
                </Show>
            </Show>
        </Show>
    );
}

/** Every part, for a test that renders them together. The bar registers {@link SummaryPartStatus} once per part. */
export function SummaryStatus(props: SummaryStatusProps): JSX.Element {
    const summary = useSummary(props);
    return (
        <For each={PARTS}>
            {(part) => <SummaryPartView summary={summary} part={part} />}
        </For>
    );
}

/** One part, registered as its own status-bar item. */
export function SummaryPartStatus(props: SummaryStatusProps & { part: BarPart }): JSX.Element {
    const summary = useSummary(props);
    return <SummaryPartView summary={summary} part={props.part} />;
}

SummaryStatus.displayName = "SummaryStatus";
SummaryPartStatus.displayName = "SummaryPartStatus";
