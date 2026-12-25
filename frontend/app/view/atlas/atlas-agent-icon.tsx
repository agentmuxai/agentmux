// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The two icons every agent node in Atlas wears: the harness it runs on, with the maker of the model answering as the
 * small badge. It is the same pair (and the same rule) the agent pane header, its tab and the Swarm rows draw —
 * `pane-icon-input.ts` — resolved from the agent's live runtime row, so a model switch, a route change or a move to
 * another harness shows on the map with no reload. A node of another machine reports only its harness, and a stopped
 * agent has no row: those draw the harness with its usual maker, as their Swarm rows do, never a guessed model.
 */

import { DualProviderLogo } from "@/app/element/DualProviderLogo";
import { tip } from "@/app/element/tip";
import { MOS } from "@/app/store/global";
import { t } from "@/app/i18n/i18n";
import { effectiveModelFacts, effectiveProvider } from "@/app/view/agent/icon-facts";
import { iconInputFor, samePaneIconInput } from "@/app/view/agent/pane-icon-input";
import { createMemo, Show, type JSX } from "solid-js";
import type { AtlasAgent } from "./atlas-graph";

/** Below this map scale the badge would be under 6 px on screen (DualProviderLogo's 10 px badge times 0.6): it is
 *  dropped and the harness mark kept, so an icon never reads as a muddy dot. A fitted map below it shows
 *  compact cards, which have no icon (`atlas-layout.ts` MIN_READABLE_K). */
export const MIN_BADGE_SCALE = 0.6;

/** The pane meta a local node's agent launched with; null for another machine's agent or one with no pane. */
function nodeMeta(blockId: string | null): Record<string, unknown> | null {
    if (!blockId) return null;
    try {
        return MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))()?.meta ?? null;
    } catch {
        return null;
    }
}

/**
 * An agent node's icon, at `size` (the harness mark; the badge is the shared component's). `scale` is the map's zoom:
 * under `MIN_BADGE_SCALE` the badge is left off. Nothing known (no harness, no meta) draws a muted ring, so the node's
 * name keeps its place.
 */
export function AtlasAgentIcon(props: { agent: AtlasAgent; size?: number; scale?: number }): JSX.Element {
    const meta = () => nodeMeta(props.agent.blockId);
    // Compared by value: a meta or runtime write that changed neither harness nor vendor builds no new icon.
    const shown = createMemo(
        () => iconInputFor(meta(), props.agent.provider, effectiveModelFacts(meta()), effectiveProvider(meta())),
        null,
        { equals: samePaneIconInput }
    );
    const size = () => props.size ?? 16;
    return (
        <Show
            when={shown()}
            fallback={
                <span
                    class="atlas-node__icon atlas-node__icon--unknown"
                    style={{ width: `${size()}px`, height: `${size()}px` }}
                    role="img"
                    aria-label={t("swarm.provider.unknown")}
                    {...tip(t("atlas.node.providerUnknown"))}
                >
                    <i class="fa-regular fa-circle" aria-hidden="true" />
                </span>
            }
        >
            {(input) => (
                <DualProviderLogo
                    class="atlas-node__icon"
                    harness={input().harness}
                    vendor={props.scale !== undefined && props.scale < MIN_BADGE_SCALE ? "" : input().vendor}
                    vendorLabel={input().modelText}
                    size={size()}
                />
            )}
        </Show>
    );
}
