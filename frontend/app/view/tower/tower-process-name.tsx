// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { TowerProcess } from "@/app/store/rpc-api";
import { type JSX, Show } from "solid-js";
import { KindIcon } from "./tower-kind-ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";

/** A process row's name, after its kind's icon
 *  (SPEC_TOWER_THEME_SURFACE_AND_COLOR_2026_10_17.md §3.3). AgentMux's own processes say what they are ("GPU",
 *  "Renderer · window Main"), since many run the same executable; the
 *  executable's name follows, muted. The process an agent's tool call runs
 *  says which call ("⟵ Run the srv tests"), as the agent described it
 *  (SPEC_TOWER_AGENT_CENTRIC_VIEWS_2026_10_08.md §3.1, §5.3). Both follow the
 *  name in a tail that takes only the room the name leaves; a row's own extras
 *  (`children`: a task badge, "exited …") go at the end of it, so they follow
 *  the name too rather than the tail's far edge. */
export function ProcessName(props: { process: TowerProcess; children?: JSX.Element }): JSX.Element {
    return (
        <>
            <KindIcon kind={props.process.kind} provider={props.process.provider} />
            <span class="tower-label">{props.process.detail || props.process.name || t("tower.process.pid", { pid: String(props.process.pid) })}</span>
            <span class="tower-name-tail">
                <Show when={props.process.detail}>
                    <span class="tower-muted tower-exe">{props.process.name}</span>
                </Show>
                <Show when={props.process.started_by}>
                    {(call) => (
                        <span class="tower-started-by" {...tip(`Started for the agent's tool call: ${call()}`)}>
                            ⟵ {call()}
                        </span>
                    )}
                </Show>
                {props.children}
            </span>
        </>
    );
}
