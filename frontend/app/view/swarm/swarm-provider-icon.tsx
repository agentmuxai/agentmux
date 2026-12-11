// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createMemo, Show, type JSX } from "solid-js";
import { DualProviderLogo } from "@/app/element/DualProviderLogo";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { iconInputFor, samePaneIconInput } from "@/app/view/agent/pane-icon-input";
import { effectiveModelFacts, effectiveProvider } from "@/app/view/agent/icon-facts";

/** Why a remote row has no provider: its instance didn't say. */
export const remoteProviderUnknown = (): string => t("swarm.provider.remoteUnknown");
/** Why a local row has no provider. */
export const localProviderUnknown = (): string => t("swarm.provider.localUnknown");

/**
 * An agent's icon in the Swarm: the harness with the model's maker as the small badge, the mark the agent's pane tab
 * draws (`iconInputFor` is the one rule). A row with a pane passes its block meta; one without (a remote agent) only
 * its provider. With none known, a neutral mark of the same size keeps the rows aligned. It is never the AgentMux
 * logo, which would read as the agent's provider (REPORT_SWARM_REMOTE_PROVIDER_ICON_RCA_2026_10_18.md §6.2).
 */
export function SwarmProviderIcon(props: {
    provider: string | null | undefined;
    meta?: Record<string, unknown> | null;
    unknownTitle: string;
}): JSX.Element {
    // Compared by value: a block-meta or runtime write that changes neither harness nor vendor builds no new icon.
    const shown = createMemo(
        () => iconInputFor(props.meta, props.provider, effectiveModelFacts(props.meta), effectiveProvider(props.meta)),
        null,
        { equals: samePaneIconInput }
    );
    return (
        <Show
            when={shown()}
            fallback={
                <span class="swarm-provider-unknown" role="img" aria-label={t("swarm.provider.unknown")} {...tip(props.unknownTitle)}>
                    <i class="fa-regular fa-circle" aria-hidden="true" />
                </span>
            }
        >
            {(s) => <DualProviderLogo harness={s().harness} vendor={s().vendor} vendorLabel={s().modelText} size={16} />}
        </Show>
    );
}
