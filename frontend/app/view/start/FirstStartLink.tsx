// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The way back from My Agents for a new install that skipped the first start and has no foreman (spec §5). */

import { type JSX, Show } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { AgentDefinition } from "@/app/store/rpc-api";

import { firstStartState, writeFirstStart } from "@/app/store/first-start-state";
import { hasForeman } from "./first-start";

export function FirstStartLink(props: { agents: AgentDefinition[] }): JSX.Element {
    return (
        <Show when={firstStartState() === "skipped" && !hasForeman(props.agents)}>
            <div>
                <Button variant="link" onClick={() => writeFirstStart({ state: "open" })} data-testid="first-start-link">
                    {t("firstStart.link")}
                </Button>
            </div>
        </Show>
    );
}
