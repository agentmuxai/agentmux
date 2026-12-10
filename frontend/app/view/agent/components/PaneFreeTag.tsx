// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The open pane's Free tag, beside its NATIVE / CONTAINER label. It reads "Free" only while the pane is on a free
 * route model; for a type that could run one it reads "Free option", so a pane on a paid plan never says it is free.
 */

import { Tag } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createMemo, Show, type JSX } from "solid-js";
import { onFreeModelTag, providerFreeTag } from "../defaults/provider-access-model";
import { readRouteModel } from "../route-model";
import { isContainerAgentMode } from "@/util/runtime-kind";
import { AccessTagDetail } from "./AccessTagDetail";

export interface PaneFreeTagProps {
    providerId: string | undefined;
    agentMode: string | undefined;
    meta: Record<string, unknown> | undefined;
}

export const PaneFreeTag = (props: PaneFreeTagProps): JSX.Element => {
    const shown = createMemo(() => {
        const provider = props.providerId ?? "";
        // No model route reaches a Codex agent in a container.
        if (provider === "codex" && isContainerAgentMode(props.agentMode)) return null;
        const now = new Date();
        const on = onFreeModelTag(provider, readRouteModel(props.meta), now);
        if (on) return { tag: on, label: t("access.pane.onFree") };
        const could = providerFreeTag(provider, now);
        return could ? { tag: could, label: t("access.pane.option") } : null;
    });
    return (
        <Show when={shown()}>
            {(s) => (
                // One element, so the strip's slot measures it as one.
                <span class="agent-composer-strip-free">
                    <Tag size="xs" tone={s().tag.tone} icon="gift" detail={<AccessTagDetail tag={s().tag} />}>
                        {s().label}
                    </Tag>
                </span>
            )}
        </Show>
    );
};
