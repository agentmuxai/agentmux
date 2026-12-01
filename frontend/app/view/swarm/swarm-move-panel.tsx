// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Move N agents to…" of the fleet toolbar (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md §6, several agents). The
 * button, and the panel it opens in the toolbar's own place, never a window modal: the computers on the LAN to choose from, and one
 * button that asks the person at that computer, for each selected agent in turn (one transfer at a time, each its own ask). A move
 * that fails stops the rest and the list says which were not started. The calls are the window's own (`agent.move-to-computer`).
 */

import { createMemo, createSignal, For, Show, type JSX } from "solid-js";
import { Button, CloseButton } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { lanInstancesAtom, MOS } from "@/app/store/global";
import { getHostName } from "@/app/store/misc-utils";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { computerChoices, MOVE_TIMEOUT_MS, movedLine, type ComputerChoice } from "@/app/view/agent/components/my-agents-move";
import { actionableKeys } from "./swarm-filter-state";
import { agentUidOfBlockMeta } from "./swarm-open-parked";
import { moveTargets, runMoves, waitingRows, type MoveProgress, type MoveTarget } from "./swarm-move";
import type { SwarmViewModel } from "./swarm-model";

/** The agent a pane runs, from the pane's own meta: its instance when the pane is bound to one (a launch from a template stores the
 *  template in `agentId`), else its id; null for a pane that is not an agent of this AgentMux. */
export function agentIdOfBlock(blockId: string): string | null {
    const block = MOS.getMuxObjectAtom<Block>(`block:${blockId}`)();
    return agentUidOfBlockMeta(block?.meta as Record<string, unknown> | undefined).trim() || null;
}

/** The selected agents of this computer that can be moved, and those left out with why. */
export function selectedMoves(model: SwarmViewModel) {
    return moveTargets(actionableKeys(model, model.selectedBlockIdsAtom()), model.fleetTargets(), agentIdOfBlock);
}

const otherComputers = (): ComputerChoice[] => computerChoices(lanInstancesAtom(), getHostName());

/** The toolbar's Move N… button, with its panel below it while it is open. Only there while another computer is on the LAN. */
export function MoveSelection(props: { model: SwarmViewModel }): JSX.Element {
    const [open, setOpen] = createSignal(false);
    const movable = () => selectedMoves(props.model).targets.length;
    const why = () => (props.model.selectedBlockIdsAtom().size === 0 ? t("swarm.fleet.selectToMove") : t("swarm.fleet.nothingMovable"));
    return (
        <Show when={otherComputers().length > 0}>
            <Button
                class="swarm-fleet-btn"
                icon="arrow-right-arrow-left"
                data-swarm-place="move"
                disabled={props.model.fleetActionInFlightAtom() || movable() === 0}
                title={movable() === 0 ? why() : undefined}
                onClick={() => setOpen(true)}
            >
                {t("swarm.fleet.moveN", { n: movable() })}
            </Button>
            <Show when={open()}>
                <SwarmMovePanel model={props.model} onClose={() => setOpen(false)} />
            </Show>
        </Show>
    );
}

const ICONS: Record<MoveProgress["state"], string> = {
    waiting: "fa-clock",
    asking: "fa-hourglass-half",
    moved: "fa-check",
    failed: "fa-triangle-exclamation",
    "not-started": "fa-minus",
};
const ROW_CLASS: Record<MoveProgress["state"], string> = {
    waiting: "",
    asking: "swarm-fleet-result-row--held",
    moved: "swarm-fleet-result-row--ok",
    failed: "swarm-fleet-result-row--fail",
    "not-started": "",
};

/** The panel's state: which computer is chosen, whether a run is out, and where each agent stands. */
function createRun(targets: MoveTarget[]) {
    const [chosen, setChosen] = createSignal<string | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [rows, setRows] = createSignal<MoveProgress[]>(waitingRows(targets));
    const [ran, setRan] = createSignal(false);
    const choices = createMemo(otherComputers);
    const choice = () => choices().find((c) => c.host === chosen());
    const ask = async (): Promise<void> => {
        const to = choice();
        if (!to || busy()) return;
        setBusy(true);
        setRan(true);
        try {
            const move = async (target: MoveTarget): Promise<string> => {
                const r = await RpcApi.AgentMoveToComputerCommand(TabRpcClient, { agent: target.agentId, host: to.host }, { timeout: MOVE_TIMEOUT_MS });
                return movedLine(r.answer, to.label);
            };
            await runMoves(targets, move, setRows);
        } finally {
            setBusy(false);
        }
    };
    return { chosen, setChosen, busy, rows, ran, choices, choice, ask };
}
type Run = ReturnType<typeof createRun>;

/** The computers to choose from, who is asked, and the one button that starts the run. */
function ChooseComputer(props: { run: Run; count: number }): JSX.Element {
    const { run } = props;
    return (
        <>
            <Show
                when={run.choices().length > 0}
                fallback={
                    <p class="swarm-move-note" data-testid="swarm-move-none">
                        {t("agentMove.noComputers")}
                    </p>
                }
            >
                <div class="swarm-move-computers" role="group" aria-label={t("agentMove.computers")}>
                    <For each={run.choices()}>
                        {(c) => (
                            <Button
                                icon="desktop"
                                tone={run.chosen() === c.host ? "accent" : undefined}
                                aria-pressed={run.chosen() === c.host}
                                title={c.os || undefined}
                                disabled={run.busy()}
                                data-testid="swarm-move-computer"
                                onClick={() => run.setChosen(c.host)}
                            >
                                {c.label}
                            </Button>
                        )}
                    </For>
                </div>
            </Show>
            <Show when={run.choice()}>{(c) => <p class="swarm-move-note">{t("agentMove.asks", { computer: c().label })}</p>}</Show>
            <div class="swarm-move-actions">
                <Button
                    tone="accent"
                    icon="arrow-right-arrow-left"
                    busy={run.busy()}
                    disabled={run.busy() || !run.choice() || props.count === 0}
                    data-testid="swarm-move-ask"
                    onClick={run.ask}
                >
                    {run.choice() ? t("agentMove.ask", { computer: run.choice()!.label }) : t("agentMove.chooseFirst")}
                </Button>
            </div>
        </>
    );
}

/** Each agent of the run: moved, failed with the reason, or not started. */
function MoveRows(props: { rows: MoveProgress[] }): JSX.Element {
    return (
        <div class="swarm-fleet-result-rows" data-testid="swarm-move-rows">
            <For each={props.rows}>
                {(row) => (
                    <div class={`swarm-fleet-result-row ${ROW_CLASS[row.state]}`} data-state={row.state}>
                        <i class={`fa-solid ${ICONS[row.state]}`} /> {row.target.name}
                        <Show when={row.line}> — {row.line}</Show>
                    </div>
                )}
            </For>
        </div>
    );
}

export function SwarmMovePanel(props: { model: SwarmViewModel; onClose: () => void }): JSX.Element {
    // What was selected when the panel opened: a run is for those agents, whatever is ticked while it goes on.
    const start = selectedMoves(props.model);
    const run = createRun(start.targets);
    const count = start.targets.length;
    return (
        <div class="swarm-fleet-result-panel swarm-move-panel" data-testid="swarm-move-panel" data-operator-only="">
            <div class="swarm-fleet-result-header">
                <span>{t("swarm.move.title", { count })}</span>
                <Show when={!run.busy()}>
                    <CloseButton size="sm" label={t("agentMove.close")} onClick={props.onClose} />
                </Show>
            </div>
            <div class="swarm-move-body">
                <Show when={!run.ran()}>
                    <p class="swarm-move-note">{t("swarm.move.intro", { count })}</p>
                    <Show when={start.skipped.length > 0}>
                        <p class="swarm-move-note" data-testid="swarm-move-skipped">
                            {t("swarm.move.skipped")} {start.skipped.map((s) => `${s.name} (${s.why})`).join("; ")}
                        </p>
                    </Show>
                    <ChooseComputer run={run} count={count} />
                </Show>
                <Show when={run.busy()}>
                    <p class="swarm-move-note" role="status" data-testid="swarm-move-busy">
                        {t("agentMove.waiting", { computer: run.choice()?.label ?? "" })}
                    </p>
                </Show>
            </div>
            <Show when={run.ran()}>
                <MoveRows rows={run.rows()} />
            </Show>
        </div>
    );
}
