// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * SwarmMovePanel: "Move N agents to…" of the fleet toolbar (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md §6, several
 * agents). A panel in the toolbar's own place, never a window modal: the computers on the LAN to choose from, and one button that asks
 * the person at that computer, for each selected agent in turn (one transfer at a time, each its own ask). A move that fails stops the
 * rest and the list says which were not started. The calls are the window's own (`agent.move-to-computer`).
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
import { moveTargets, runMoves, waitingRows, type MoveProgress, type MoveTarget } from "./swarm-move";
import type { SwarmViewModel } from "./swarm-model";

/** The agent a pane runs, from the pane's own meta; null for a pane that is not an agent of this AgentMux. */
export function agentIdOfBlock(blockId: string): string | null {
    const block = MOS.getMuxObjectAtom<Block>(`block:${blockId}`)();
    const id = block?.meta?.["agentId"];
    return typeof id === "string" && id.trim() !== "" ? id : null;
}

/** The selected agents of this computer that can be moved, and those left out with why. */
export function selectedMoves(model: SwarmViewModel) {
    return moveTargets(actionableKeys(model, model.selectedBlockIdsAtom()), model.fleetTargets(), agentIdOfBlock);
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

export function SwarmMovePanel(props: { model: SwarmViewModel; onClose: () => void }): JSX.Element {
    // What was selected when the panel opened: a run is for those agents, whatever is ticked while it goes on.
    const start = selectedMoves(props.model);
    const targets: MoveTarget[] = start.targets;
    const [chosen, setChosen] = createSignal<string | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [rows, setRows] = createSignal<MoveProgress[]>(waitingRows(targets));
    const [ran, setRan] = createSignal(false);

    const choices = createMemo<ComputerChoice[]>(() => computerChoices(lanInstancesAtom(), getHostName()));
    const choice = () => choices().find((c) => c.host === chosen());

    const ask = async (): Promise<void> => {
        const to = choice();
        if (!to || busy()) return;
        setBusy(true);
        setRan(true);
        try {
            await runMoves(
                targets,
                async (target) => {
                    const r = await RpcApi.AgentMoveToComputerCommand(TabRpcClient, { agent: target.agentId, host: to.host }, { timeout: MOVE_TIMEOUT_MS });
                    return movedLine(r.answer, to.label);
                },
                setRows
            );
        } finally {
            setBusy(false);
        }
    };

    return (
        <div class="swarm-fleet-result-panel swarm-move-panel" data-testid="swarm-move-panel" data-operator-only="">
            <div class="swarm-fleet-result-header">
                <span>{t("swarm.move.title", { count: targets.length })}</span>
                <Show when={!busy()}>
                    <CloseButton size="sm" label={t("agentMove.close")} onClick={props.onClose} />
                </Show>
            </div>
            <div class="swarm-move-body">
                <Show when={!ran()}>
                    <p class="swarm-move-note">{t("swarm.move.intro", { count: targets.length })}</p>
                    <Show when={start.skipped.length > 0}>
                        <p class="swarm-move-note" data-testid="swarm-move-skipped">
                            {t("swarm.move.skipped")}{" "}
                            {start.skipped.map((s) => `${s.name} (${s.why})`).join("; ")}
                        </p>
                    </Show>
                    <Show
                        when={choices().length > 0}
                        fallback={
                            <p class="swarm-move-note" data-testid="swarm-move-none">
                                {t("agentMove.noComputers")}
                            </p>
                        }
                    >
                        <div class="swarm-move-computers" role="group" aria-label={t("agentMove.computers")}>
                            <For each={choices()}>
                                {(c) => (
                                    <Button
                                        icon="desktop"
                                        tone={chosen() === c.host ? "accent" : undefined}
                                        aria-pressed={chosen() === c.host}
                                        title={c.os || undefined}
                                        disabled={busy()}
                                        data-testid="swarm-move-computer"
                                        onClick={() => setChosen(c.host)}
                                    >
                                        {c.label}
                                    </Button>
                                )}
                            </For>
                        </div>
                    </Show>
                    <Show when={choice()}>
                        {(c) => <p class="swarm-move-note">{t("agentMove.asks", { computer: c().label })}</p>}
                    </Show>
                    <div class="swarm-move-actions">
                        <Button
                            tone="accent"
                            icon="arrow-right-arrow-left"
                            busy={busy()}
                            disabled={busy() || !choice() || targets.length === 0}
                            data-testid="swarm-move-ask"
                            onClick={ask}
                        >
                            {choice() ? t("agentMove.ask", { computer: choice()!.label }) : t("agentMove.chooseFirst")}
                        </Button>
                    </div>
                </Show>
                <Show when={busy()}>
                    <p class="swarm-move-note" role="status" data-testid="swarm-move-busy">
                        {t("agentMove.waiting", { computer: choice()?.label ?? "" })}
                    </p>
                </Show>
            </div>
            <Show when={ran()}>
                <div class="swarm-fleet-result-rows" data-testid="swarm-move-rows">
                    <For each={rows()}>
                        {(row) => (
                            <div class={`swarm-fleet-result-row ${ROW_CLASS[row.state]}`} data-state={row.state}>
                                <i class={`fa-solid ${ICONS[row.state]}`} /> {row.target.name}
                                <Show when={row.line}> — {row.line}</Show>
                            </div>
                        )}
                    </For>
                </div>
            </Show>
        </div>
    );
}
