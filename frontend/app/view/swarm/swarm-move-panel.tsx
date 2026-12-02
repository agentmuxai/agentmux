// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Move N agents to…" of the fleet toolbar (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md §6, several agents). The
 * button, and the panel it opens in the toolbar's own place, never a window modal: the computers on the LAN to choose from, and one
 * button that asks the person at that computer, for each selected agent in turn (one transfer at a time, each its own ask). The run
 * itself, its progress and its results, is [`MoveRunPanel`], which the list mounts apart from the toolbar so that clearing the
 * selection does not take it away (swarm-move-run.ts). A move that fails stops the rest and the list says which were not started.
 */

import { createMemo, createSignal, For, Show, type JSX } from "solid-js";
import { Button, CloseButton } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { lanInstancesAtom, MOS } from "@/app/store/global";
import { getHostName } from "@/app/store/misc-utils";
import { computerChoices, type ComputerChoice } from "@/app/view/agent/components/my-agents-move";
import { actionableKeys } from "./swarm-filter-state";
import { moveTargets, type MoveProgress } from "./swarm-move";
import { dismissMoveRun, moveRun, startMoveRun } from "./swarm-move-run";
import type { SwarmViewModel } from "./swarm-model";
import { agentUidOfBlockMeta } from "./swarm-open-parked";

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
                disabled={props.model.fleetActionInFlightAtom() || moveRun()?.busy || movable() === 0}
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

/** The computers to choose from, who is asked, and the one button that starts the run. */
function ChooseComputer(props: { choices: ComputerChoice[]; chosen: string | null; onChoose: (host: string) => void; onAsk: () => void; count: number }): JSX.Element {
    const choice = () => props.choices.find((c) => c.host === props.chosen);
    return (
        <>
            <Show
                when={props.choices.length > 0}
                fallback={
                    <p class="swarm-move-note" data-testid="swarm-move-none">
                        {t("agentMove.noComputers")}
                    </p>
                }
            >
                <div class="swarm-move-computers" role="group" aria-label={t("agentMove.computers")}>
                    <For each={props.choices}>
                        {(c) => (
                            <Button
                                icon="desktop"
                                tone={props.chosen === c.host ? "accent" : undefined}
                                aria-pressed={props.chosen === c.host}
                                title={c.os || undefined}
                                data-testid="swarm-move-computer"
                                onClick={() => props.onChoose(c.host)}
                            >
                                {c.label}
                            </Button>
                        )}
                    </For>
                </div>
            </Show>
            <Show when={choice()}>{(c) => <p class="swarm-move-note">{t("agentMove.asks", { computer: c().label })}</p>}</Show>
            <div class="swarm-move-actions">
                <Button
                    tone="accent"
                    icon="arrow-right-arrow-left"
                    disabled={!choice() || props.count === 0 || moveRun()?.busy}
                    data-testid="swarm-move-ask"
                    onClick={props.onAsk}
                >
                    {choice() ? t("agentMove.ask", { computer: choice()!.label }) : t("agentMove.chooseFirst")}
                </Button>
            </div>
        </>
    );
}

export function SwarmMovePanel(props: { model: SwarmViewModel; onClose: () => void }): JSX.Element {
    // What was selected when the panel opened: a run is for those agents, whatever is ticked after.
    const start = selectedMoves(props.model);
    const [chosen, setChosen] = createSignal<string | null>(null);
    const choices = createMemo(otherComputers);
    const count = start.targets.length;
    // The run goes on in its own panel, apart from this one, which closes: clearing the selection must not take the run away.
    const ask = () => {
        const to = choices().find((c) => c.host === chosen());
        if (!to) return;
        void startMoveRun(start.targets, to);
        props.onClose();
    };
    return (
        <div class="swarm-fleet-result-panel swarm-move-panel" data-testid="swarm-move-panel" data-operator-only="">
            <div class="swarm-fleet-result-header">
                <span>{t("swarm.move.title", { count })}</span>
                <CloseButton size="sm" label={t("agentMove.close")} onClick={props.onClose} />
            </div>
            <div class="swarm-move-body">
                <p class="swarm-move-note">{t("swarm.move.intro", { count })}</p>
                <Show when={start.skipped.length > 0}>
                    <p class="swarm-move-note" data-testid="swarm-move-skipped">
                        {t("swarm.move.skipped")} {start.skipped.map((s) => `${s.name} (${s.why})`).join("; ")}
                    </p>
                </Show>
                <ChooseComputer choices={choices()} chosen={chosen()} onChoose={setChosen} onAsk={ask} count={count} />
            </div>
        </div>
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

/** The run in progress, or the one that just finished: each agent moved, failed with the reason, or not started. Mounted by the list
 *  beside the other fleet results, so it stays when the selection is cleared; its close is there once nothing is out. */
export function MoveRunPanel(): JSX.Element {
    return (
        <Show when={moveRun()}>
            {(run) => (
                <div class="swarm-fleet-result-panel swarm-move-run" data-testid="swarm-move-run" data-operator-only="">
                    <div class="swarm-fleet-result-header">
                        <span>{t("swarm.move.runTitle", { computer: run().computer })}</span>
                        <Show when={!run().busy}>
                            <CloseButton size="sm" label={t("swarm.fleet.dismiss")} onClick={dismissMoveRun} />
                        </Show>
                    </div>
                    <Show when={run().busy}>
                        <p class="swarm-move-note swarm-move-run-note" role="status" data-testid="swarm-move-busy">
                            {t("agentMove.waiting", { computer: run().computer })}
                        </p>
                    </Show>
                    <div class="swarm-fleet-result-rows" data-testid="swarm-move-rows">
                        <For each={run().rows}>
                            {(row) => (
                                <div class={`swarm-fleet-result-row ${ROW_CLASS[row.state]}`} data-state={row.state}>
                                    <i class={`fa-solid ${ICONS[row.state]}`} /> {row.target.name}
                                    <Show when={row.line}> — {row.line}</Show>
                                </div>
                            )}
                        </For>
                    </div>
                </div>
            )}
        </Show>
    );
}
