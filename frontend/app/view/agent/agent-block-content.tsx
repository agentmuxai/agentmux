// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Split out of agent-view.tsx (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §3.5 step 1).

import { createRenderEffect, onCleanup, Show, type JSX } from "solid-js";
import { markRemotePane, remoteTargetOf } from "@/app/store/remote-pane-guard";
import type { AgentViewModel } from "./agent-model";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { AgentMovedPane } from "./agent-moved-pane";
import { AgentPresentationView } from "./agent-view";
import { AgentHeldPane, HELD_META_KEY } from "./components/AgentHeldPane";
import { AgentPicker } from "./components/AgentPicker";
import { AgentHistoryTabView } from "./history/AgentHistoryTabView";
import { HISTORY_TAB_FOR_META_KEY } from "./open-history-tab";
import { paneLoad } from "./unavailable/keyring-wait";
import { claimForBlock } from "@/util/pane-claim";
import { FirstStartGate } from "../start/FirstStartGate";

/**
 * Content half of the agent pane — becomes `AgentViewModel.viewComponent`.
 * Switches between the agent picker and the live presentation view (or the
 * read-only history reader). Constructed fresh per stack member, exactly
 * like every other `viewComponent` — the "one instance, one immutable
 * blockId for its lifetime" `ViewModel` contract is unchanged here.
 *
 * The pane-scope modal layer is the block frame's (`block.tsx`), for every kind of pane: the launch
 * picker's `useModalLayer()` and the requests raised for this pane (`PaneRequestModals`) resolve to it.
 * SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md D3.
 */
export const AgentBlockContent = ({ model }: { model: AgentViewModel }): JSX.Element => {
    const block = model.blockAtom;
    const agentId = () => block()?.meta?.["agentId"];
    // A remote pane (another computer's agent) says so before anything below it mounts, so none of the
    // pane's calls for its agent are sent (remote-pane-guard.ts).
    const markIsMine = claimForBlock("remote-mark", model.blockId);
    createRenderEffect(() => markRemotePane(model.blockId, remoteTargetOf(block()?.meta) != null));
    onCleanup(() => markIsMine() && markRemotePane(model.blockId, false));
    // A block opened as a read-only history reader (openOrFocusHistoryTab)
    // — takes priority over the live/picker gate below, and never toggles
    // back: closing this reading posture is closing the tab, not swapping
    // content in place. See SPEC_AGENT_HISTORY_AS_TAB_AND_DRAFT_PRESERVATION_2026_08_11.md §3.1.
    const isHistoryTab = () => !!block()?.meta?.[HISTORY_TAB_FOR_META_KEY];
    // A Move in agent pane created stopped: no process runs until the person starts it.
    const held = () => block()?.meta?.[HELD_META_KEY] === true;

    // Launching an agent from this pane's picker swaps the picker out at once.
    // AgentPresentationView mounts behind its own opaque loading cover (the
    // logo), which then fades to the conversation: logo, then final content.
    // The picker used to cross-fade out on top of it for 200 ms instead, so
    // the picker's text showed through and dissolved into the logo, a flash
    // of text the owner asked to remove (2026-10-05). That fade was added
    // against a hard cut to a blank pane (SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22.md
    // §2.3), before the presentation view had its own cover from its first frame.

    // ReAgent P2 on SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md's
    // PR: owned by the model (one useAgentDefinitions() subscription per
    // ViewModel instance) instead of a fresh call here, so AgentPaneChrome
    // can read the SAME list via nodeModel.activeViewModel() instead of
    // independently subscribing a second time — see AgentViewModel.agentDefinitions'
    // own doc comment (agent-model.ts).
    const agentDefinitions = model.agentDefinitions;
    // An agent that moved to another computer (or was handed over) is not here: its pane says where it went and offers the way back.
    const moved = () => sharedAgentRuntime().rowOfBlock(model.blockId);

    return (
        <Show
            when={isHistoryTab()}
            fallback={
                <>
                    <Show when={agentId()}>
                        <Show
                            when={held()}
                            fallback={
                                <Show
                                    when={moved()?.handover}
                                    fallback={
                                        // Loaded anew after a wait for the keyring (keyring-wait.ts).
                                        <Show when={paneLoad(model.blockId)} keyed>
                                            {(_load) => (
                                                <AgentPresentationView
                                                    model={model}
                                                    agentId={agentId()}
                                                    agentDefinitions={agentDefinitions}
                                                    progressBarMount={model.progressBarMount}
                                                />
                                            )}
                                        </Show>
                                    }
                                >
                                    {(handover) => <AgentMovedPane blockId={model.blockId} agentId={moved()?.agent_id ?? ""} name={moved()?.name ?? ""} handover={handover()} />}
                                </Show>
                            }
                        >
                            <AgentHeldPane
                                blockId={model.blockId}
                                agentId={agentId() ?? ""}
                                name={String(block()?.meta?.["agentName"] ?? moved()?.name ?? agentId() ?? "")}
                            />
                        </Show>
                    </Show>
                    <Show when={!agentId()}>
                        <div class="agent-picker-host">
                            <FirstStartGate model={model} agents={agentDefinitions}>
                                <AgentPicker model={model} />
                            </FirstStartGate>
                        </div>
                    </Show>
                </>
            }
        >
            {/* No progressBarMount here — a history tab is a read-only
                reader with no live turn/working state of its own, so
                there's nothing for a progress bar to represent. */}
            <AgentHistoryTabView model={model} />
        </Show>
    );
};

AgentBlockContent.displayName = "AgentBlockContent";
