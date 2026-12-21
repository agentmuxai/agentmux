// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A sensitive jekt that waits for the agent's leader, as a note in the agent's pane, docked above the composer
 * (docs/specs/SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md section 3.4). Nothing is asked of the person: the leader reads
 * the message first, and the person's own card (jekt-needs-you) comes only if the leader raises it, or does not answer in time.
 */

import type { JSX } from "solid-js";
import { promptClassOf } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";

import { t } from "@/app/i18n/i18n";
import type { PaneRequestProps } from "@/app/store/pane-requests";
import "./JektNeedsYouCard.scss";

export interface JektWaitingForLeaderProps {
    /** How many messages wait for the leader. */
    count: () => number;
    /** The leader's name, as AgentMux knows it. */
    lead: () => string;
}

export function JektWaitingForLeaderCard(props: JektWaitingForLeaderProps & PaneRequestProps): JSX.Element {
    return (
        <section class="jekt-needs-you-card" data-prompt-class={promptClassOf("jekt.waiting-leader")} aria-label={t("jektWaitingLeader.label", { lead: props.lead() })}>
            <PromptHeader class={promptClassOf("jekt.waiting-leader")} />
            <h3 class="jekt-needs-you-title">{t("jektWaitingLeader.title", { lead: props.lead() })}</h3>
            <div class="jekt-needs-you-body">
                <p class="jekt-needs-you-more">{t("jektWaitingLeader.count", { count: props.count() })}</p>
                <p>{t("jektWaitingLeader.body")}</p>
            </div>
        </section>
    );
}
