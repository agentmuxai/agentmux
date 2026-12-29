// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Swarm's agents that have no row of their own: one row each, from the agent's definition
// (name, provider) and its runtime state (store/agent-runtime.ts). They are listed apart from the live
// agents' rows: those are keyed by block and carry a Supervisor, a selection and a stream of
// activity, none of which these have. Two groups: the ones that run with no pane (started with no
// pane, or whose block the Swarm does not list), and the stopped ones. Start runs a stopped one with no
// pane and Open starts it in one; a running one only needs Open.

import { RowHead } from "./swarm-row-head";
import { Button } from "@/app/element/ui/Button";
import { MOS } from "@/app/store/global";
import { hasProcess } from "@/app/store/agent-runtime";
import { AgentRuntimeChip } from "@/app/view/agent/components/AgentRuntimeChip";
import { RemovedHarnessActions } from "@/app/view/agent/components/RemovedHarnessActions";
import { withoutErrorCode } from "@/app/util/error-code";
import { retiredProviderReason, supersededProvider } from "@/app/view/agent/providers/retired-providers";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import { createMemo, createSignal, createUniqueId, For, onCleanup, onMount, Show, type Accessor, type JSX } from "solid-js";
import { seatsByAgent } from "@/app/agent-model/seat-format";
import { watchAgentList } from "@/app/view/agent/use-agent-list";
import type { SeatSummary } from "@/types/rpc/SeatSummary";
import { localProviderUnknown, SwarmProviderIcon } from "./swarm-provider-icon";
import { SwarmSeatPill } from "./swarm-seats";
import { HeldNote } from "./swarm-row-notes";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";

/** The meta of the block a stopped agent keeps its desired state and held input in, once it has one. */
function blockMeta(blockId: string | undefined): Record<string, any> | undefined {
    return blockId ? MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))()?.meta : undefined;
}

/** An agent that has a process (or a limit or sign-in problem that stops its turns, not its life): it runs, with no
 *  pane the Swarm lists it by. The same states the status bar counts as running (store/agent-runtime.ts). */
function runsWithoutPane(agent: Pick<AgentRuntime, "state">): boolean {
    return hasProcess(agent.state);
}

type Action = (a: AgentRuntime) => Promise<string | undefined> | void;

/** The seats of this machine's agents by uid, from `listagents`: an agent with no pane has no block meta to read
 *  its seat from. Kept current with `agents:changed`. */
function useAgentSeats(): Accessor<ReadonlyMap<string, SeatSummary>> {
    const [seats, setSeats] = createSignal<ReadonlyMap<string, SeatSummary>>(new Map());
    onMount(() => {
        const stop = watchAgentList((list) => setSeats(seatsByAgent(list.filter((d) => !d.is_seeded))));
        onCleanup(stop);
    });
    return seats;
}

/** What a pressed Start or Open is doing: the agents with one out, and why srv refused one. */
function createRowRunner() {
    const [refused, setRefused] = createSignal<Record<string, string>>({});
    // The agents with a start or an open out: the row says so, and a second press waits for the first.
    const [busy, setBusy] = createSignal<ReadonlySet<string>>(new Set());
    const run = async (agent: AgentRuntime, action: Action) => {
        if (busy().has(agent.agent_id)) return;
        setRefused((prev) => ({ ...prev, [agent.agent_id]: "" }));
        setBusy((prev) => new Set(prev).add(agent.agent_id));
        try {
            const why = await action(agent);
            if (why) setRefused((prev) => ({ ...prev, [agent.agent_id]: why }));
        } finally {
            setBusy((prev) => {
                const next = new Set(prev);
                next.delete(agent.agent_id);
                return next;
            });
        }
    };
    return { refused, busy, run };
}

type Runner = ReturnType<typeof createRowRunner>;

/** One agent's row: a click on it is its Open button (a press on a control inside it is that control's own). */
function NoPaneRow(props: {
    agent: AgentRuntime;
    seat: SeatSummary | undefined;
    runner: Runner;
    onOpen: Action;
    onStart: Action;
}): JSX.Element {
    const runner = props.runner;
    const agent = () => props.agent;
    const id = createUniqueId();
    return (
        <>
            <div
                class="swarm-stopped__row"
                data-agent-id={agent().agent_id}
                role="button"
                tabIndex={0}
                aria-labelledby={`${id}-name ${id}-status`}
                aria-describedby={`${id}-icon ${id}-marks`}
                onClick={(e) => {
                    if ((e.target as Element).closest("button")) return;
                    void runner.run(agent(), props.onOpen);
                }}
                onKeyDown={(e) => {
                    if (e.target !== e.currentTarget || (e.key !== "Enter" && e.key !== " ")) return;
                    e.preventDefault();
                    void runner.run(agent(), props.onOpen);
                }}
            >
                <RowHead
                    id={id}
                    class="swarm-stopped__head"
                    status={<AgentRuntimeChip state={agent().state} detail={agent().detail} blocked={agent().blocked} />}
                    actions={
                        <>
                            <Show when={!runsWithoutPane(agent())}>
                                <Button
                                    density="compact"
                                    aria-label={t("swarm.stopped.startNamed", { name: agent().name })}
                                    title={t("swarm.stopped.startTitle")}
                                    disabled={runner.busy().has(agent().agent_id)}
                                    onClick={() => runner.run(agent(), props.onStart)}
                                >
                                    {runner.busy().has(agent().agent_id) ? t("swarm.stopped.starting") : t("swarm.stopped.start")}
                                </Button>
                            </Show>
                            <Button
                                density="compact"
                                aria-label={t("swarm.stopped.openNamed", { name: agent().name })}
                                title={runsWithoutPane(agent()) ? t("swarm.stopped.showInPane") : t("swarm.stopped.openInPane")}
                                disabled={runner.busy().has(agent().agent_id)}
                                onClick={() => runner.run(agent(), props.onOpen)}
                            >
                                {t("swarm.stopped.open")}
                            </Button>
                        </>
                    }
                    identity={
                        <>
                            <span class="swarm-agent-icon" id={`${id}-icon`}>
                                <SwarmProviderIcon provider={agent().provider} meta={blockMeta(agent().block_id)} unknownTitle={localProviderUnknown()} />
                            </span>
                            <span class="swarm-agent-label swarm-stopped__name" id={`${id}-name`} {...tip(t("swarm.stopped.clickToOpen", { name: agent().name }))}>
                                {agent().name}
                            </span>
                        </>
                    }
                >
                    <SwarmSeatPill seat={props.seat} />
                    <HeldNote meta={blockMeta(agent().block_id)} />
                </RowHead>
            </div>
            <Show when={runner.refused()[agent().agent_id]}>
                {(why) => (
                    <div class="swarm-stopped__error" role="alert">
                        {retiredProviderReason(agent().provider) ? withoutErrorCode(why()) : why()}
                    </div>
                )}
            </Show>
            <Show when={retiredProviderReason(agent().provider)}>
                <div class="swarm-stopped__removed">
                    <RemovedHarnessActions agentId={agent().agent_id} name={agent().name} />
                </div>
            </Show>
            <Show when={supersededProvider(agent().provider)}>
                {(replacedBy) => (
                    <div class="swarm-stopped__removed">
                        <RemovedHarnessActions agentId={agent().agent_id} name={agent().name} replacedBy={replacedBy()} />
                    </div>
                )}
            </Show>
        </>
    );
}

export function StoppedAgents(props: {
    /** The agents with no row of their own: the ones that run with no pane, and the stopped ones. */
    agents: Accessor<AgentRuntime[]>;
    /** Whether live agents are listed above: the stopped list starts folded then, open when it is all there is. */
    hasLive: Accessor<boolean>;
    /** Resolves to why srv refused, shown under the row. */
    onOpen: Action;
    /** Runs the agent with no pane; resolves to why srv refused, shown under the row. */
    onStart: Action;
}): JSX.Element {
    const [folded, setFolded] = createSignal<boolean | null>(null);
    const runner = createRowRunner();
    const seats = useAgentSeats();
    const running = createMemo(() => props.agents().filter(runsWithoutPane));
    const stopped = createMemo(() => props.agents().filter((a) => !runsWithoutPane(a)));
    const isFolded = () => folded() ?? (props.hasLive() || running().length > 0);
    return (
        <>
            <Show when={running().length > 0}>
                <section class="swarm-stopped swarm-nopane" aria-label={t("swarm.stopped.runningNoPane")}>
                    <div class="swarm-stopped__heading swarm-nopane__heading">
                        {t("swarm.stopped.runningNoPane")}
                        <span class="swarm-stopped__count">{running().length}</span>
                    </div>
                    <For each={running()}>
                        {(agent) => <NoPaneRow agent={agent} seat={seats().get(agent.agent_id)} runner={runner} onOpen={props.onOpen} onStart={props.onStart} />}
                    </For>
                </section>
            </Show>
            <Show when={stopped().length > 0}>
                <section class="swarm-stopped" aria-label={t("swarm.stopped.heading")}>
                    <Button
                        tone="quiet"
                        density="compact"
                        class="swarm-stopped__heading"
                        icon={isFolded() ? "chevron-right" : "chevron-down"}
                        aria-expanded={!isFolded()}
                        onClick={() => setFolded(!isFolded())}
                    >
                        {t("swarm.stopped.heading")}
                        <span class="swarm-stopped__count">{stopped().length}</span>
                    </Button>
                    <Show when={!isFolded()}>
                        <For each={stopped()}>
                            {(agent) => <NoPaneRow agent={agent} seat={seats().get(agent.agent_id)} runner={runner} onOpen={props.onOpen} onStart={props.onStart} />}
                        </For>
                    </Show>
                </section>
            </Show>
        </>
    );
}
