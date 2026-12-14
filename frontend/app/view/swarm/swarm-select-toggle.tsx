// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createMemo, Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { SwarmViewModel } from "./swarm-model";
import { actionableKeys, filterActive } from "./swarm-filter-state";
import { remoteFleetTargets } from "./swarm-fleet-targets";
import { remoteSections } from "./swarm-remote";

/**
 * "Select all" / "Select none" in one small toggle, under the filter and beside "Group by", with how
 * many agents are selected right after it. It is how a selection is started or cleared in one click, so
 * it needs no selection to be there. `ids` are the agents the filter shows: with a filter on it acts
 * on those only, and the hidden ones keep their ticks.
 */
export function SwarmSelectToggle(props: { model: SwarmViewModel; ids: () => string[] }): JSX.Element {
    const model = props.model;
    const filtering = () => filterActive(model);
    const count = () => model.selectedBlockIdsAtom().size;
    const allSelected = () => {
        const ids = props.ids();
        const selected = model.selectedBlockIdsAtom();
        return ids.length > 0 && ids.every((id) => selected.has(id));
    };
    const toggle = () => {
        if (!filtering()) return allSelected() ? model.clearSelection() : model.selectAll(props.ids());
        model.setManySelected(props.ids(), !allSelected());
    };
    // What the selection is, in a line beside the button: how many, and which of them an action won't reach.
    const remote = createMemo(() => remoteFleetTargets(remoteSections(model.otherInstancesAtom())));
    // The listed agents of this computer: this AgentMux's own and any other channel's on it, not a LAN or cloud
    // machine's. A button for them shows only while some listed agent is on another machine, since it would
    // otherwise do what Select all does.
    const hostIds = () => props.ids().filter((id) => !remote().get(id)?.otherMachine);
    const hasOtherMachines = () => hostIds().length < props.ids().length;
    const hidden = () => count() - actionableKeys(model, model.selectedBlockIdsAtom()).length;
    const otherMachines = () => {
        let n = 0;
        for (const key of actionableKeys(model, model.selectedBlockIdsAtom())) if (remote().get(key)?.otherMachine) n++;
        return n;
    };
    return (
        <Show when={props.ids().length > 0 || count() > 0}>
            <div class="swarm-select-toggle">
                <Show when={props.ids().length > 0}>
                    <Button density="compact" class="swarm-select-toggle__btn" onClick={toggle}>
                        {allSelected() ? t("swarm.select.none") : t("swarm.select.all")}
                        <Show when={filtering()}> {t("swarm.select.shown", { n: String(props.ids().length) })}</Show>
                    </Button>
                </Show>
                <Show when={hasOtherMachines() && hostIds().length > 0}>
                    <Button
                        density="compact"
                        class="swarm-select-toggle__btn"
                        title={t("swarm.select.hostTitle")}
                        onClick={() => model.selectAll(hostIds())}
                    >
                        {t("swarm.select.host")}
                    </Button>
                </Show>
                <Show when={count() > 0}>
                    <span class="swarm-select-toggle__stats" role="status">
                        {t("swarm.select.selected", { n: String(count()) })}
                        <Show when={hidden() > 0}> · {t("swarm.hiddenByFilter", { n: String(hidden()) })}</Show>
                        <Show when={otherMachines() > 0}> · {t("swarm.select.otherMachines", { n: String(otherMachines()) })}</Show>
                    </span>
                </Show>
            </div>
        </Show>
    );
}
