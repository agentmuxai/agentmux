// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { For, Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { createViewing, viewersOfPane } from "@/app/statusbar/viewing-state";

/**
 * "Being viewed by <device>", under the agent pane's header while a paired device (another computer or a phone)
 * watches this agent, with "driving" beside one that sent it a message in the last two minutes, and, first, for each
 * device driving it, what that lets the device do here: a native agent runs commands on this computer, a container
 * agent reaches what its container reaches
 * (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.1, §5.2).
 *
 * A row of its own, not an item of the top band, which drops what does not fit: nothing hides it, neither the agent
 * nor the viewer. It follows the chrome zoom like the pane's other controls.
 */
export function BeingViewedStrip(props: { blockId: string; isContainer: () => boolean }): JSX.Element {
    const viewing = createViewing();
    const here = () => viewersOfPane(viewing.viewers(), props.blockId);
    const drivers = () => here().filter((v) => v.driving);
    const driveText = (name: string) =>
        props.isContainer() ? t("beingViewed.driveContainer", { name }) : t("beingViewed.driveNative", { name });
    return (
        <Show when={here().length > 0}>
            <div
                class="agent-being-viewed"
                classList={{ "agent-being-viewed--driving": drivers().length > 0 }}
                data-zoom-scope="chrome"
                role="status"
            >
                <For each={drivers()}>{(d) => <div class="agent-being-viewed-drive">{driveText(d.device_name)}</div>}</For>
                <div class="agent-being-viewed-line">
                    <i class="fa-solid fa-eye" aria-hidden="true" />
                    <span>{t("beingViewed.by")}</span>
                    <For each={here()}>
                        {(v) => (
                            <span class="agent-being-viewed-who">
                                {v.device_name}
                                <Show when={v.driving}>
                                    <span class="agent-being-viewed-driving">{t("beingViewed.driving")}</span>
                                </Show>
                            </span>
                        )}
                    </For>
                </div>
            </div>
        </Show>
    );
}
