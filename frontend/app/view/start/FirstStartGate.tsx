// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** An empty agent pane shows the first start while it is wanted, else what it always showed. */

import { createEffect, createSignal, type JSX, Show } from "solid-js";

import { firstStartState } from "@/app/store/first-start-state";
import { wantsFirstStart } from "./first-start";
import { FirstStartScreen } from "./FirstStartScreen";
import type { FirstStartProps } from "./first-start-flow";

export function FirstStartGate(props: FirstStartProps & { children: JSX.Element }): JSX.Element {
    // Held once shown: making the foreman changes the agent list before the pane has opened it.
    const [shown, setShown] = createSignal(false);
    createEffect(() => {
        const state = firstStartState();
        if (state === "skipped" || state === "done") setShown(false);
        else if (wantsFirstStart(state, props.agents())) setShown(true);
    });
    return (
        <Show when={shown()} fallback={props.children}>
            <FirstStartScreen model={props.model} agents={props.agents} />
        </Show>
    );
}
