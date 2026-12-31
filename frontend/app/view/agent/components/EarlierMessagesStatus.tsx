// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Match, Switch, type Accessor, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import type { JumpPhase } from "../hooks/walk-back";

/**
 * Why the last Up has not landed on a message. In `.agent-transcript-actions`, over the bottom of the transcript: a
 * message lands at the top, so this never covers it, and nothing moves when it comes and goes.
 */
export const EarlierMessagesStatus = (props: { phase: Accessor<JumpPhase> }): JSX.Element => {
    const shown = (phase: JumpPhase): boolean => props.phase() === phase;
    return (
        <Switch>
            <Match when={shown("looking")}>
                <div class="agent-earlier-status" role="status">
                    {t("agentJump.looking")}
                </div>
            </Match>
            <Match when={shown("end")}>
                <div class="agent-earlier-status" role="status">
                    {t("agentJump.noEarlier")}
                </div>
            </Match>
            <Match when={shown("failed")}>
                <div class="agent-earlier-status is-failed" role="alert">
                    {t("agentJump.failed")}
                </div>
            </Match>
        </Switch>
    );
};
