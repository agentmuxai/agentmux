// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentBundlesTab — the Bundles panel of My Agents' row menu: the
 * agent's Bundles list, in order (SPEC_RENAME_KNOWLEDGE_TO_MEMORY_2026_10_06.md §3.6).
 * The picks are added, removed and reordered here, and saved on each change
 * (`setagentbundles`). From the next launch, their instructions go into the
 * agent's startup file after Global Memory, and their skills are added.
 *
 * Replaces the Startup tab, which picked one bundle to send as the agent's
 * first message; srv folds that old pick into this list.
 */

import { createResource, createSignal, Show, type JSX } from "solid-js";
import { Button, CloseButton } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { openInstructionSets } from "@/app/store/section-panes";
import { BundleListEditor } from "./BundleListEditor";
import "./AgentPrimitiveModal.scss";

interface AgentBundlesTabProps {
    agentId: string;
    /** Given when hosted in a modal (My Agents' "Bundles…"): shows a Close button. */
    onClose?: () => void;
}

export const AgentBundlesTab = (props: AgentBundlesTabProps): JSX.Element => {
    const [bundles] = createResource(() => RpcApi.ListBundlesCommand(TabRpcClient, {}));
    const [picks, setPicks] = createSignal<string[]>([]);
    const [loaded, setLoaded] = createSignal(false);
    const [saving, setSaving] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);

    void RpcApi.GetAgentBundlesCommand(TabRpcClient, { agent_id: props.agentId })
        // Loaded only by a read that worked: the save replaces the whole list, so an empty one must not be editable.
        .then((r) => {
            setPicks(r.bundle_ids);
            setLoaded(true);
        })
        .catch((e) => setError(String(e)));

    // Blank is the vanilla-CLI sentinel and system entries are Global Memory,
    // not something to pick (#2782).
    const selectable = () => (bundles() ?? []).filter((b) => !b.is_blank && !b.is_system);

    const save = async (ids: string[]): Promise<void> => {
        setError(null);
        setSaving(true);
        const before = picks();
        setPicks(ids);
        try {
            const r = await RpcApi.SetAgentBundlesCommand(TabRpcClient, { agent_id: props.agentId, bundle_ids: ids });
            setPicks(r.bundle_ids);
        } catch (e) {
            setPicks(before);
            setError(String(e));
        } finally {
            setSaving(false);
        }
    };

    // One sentence with the link inside it: a translator can move the link, the text on either side stays whole.
    const editedIn = () => t("agentBundlesTab.editedIn", { link: "\u0000" }).split("\u0000");

    return (
        <div class="agent-primitive-modal-detail">
            <div class="agent-primitive-modal-readonly">
                <span class="agent-primitive-modal-field-label">{t("agentBundlesTab.title")}</span>
                <p class="agent-primitive-modal-global-note">
                    {t("agentBundlesTab.intro")}
                </p>
                <Show when={error()}>
                    <div class="agent-primitive-modal-error">{error()}</div>
                </Show>
                <BundleListEditor
                    bundles={selectable()}
                    value={picks()}
                    onChange={(ids) => void save(ids)}
                    disabled={!loaded() || saving()}
                    testId="agent-bundles-tab-list"
                />
                <p class="agent-primitive-modal-global-note">
                    {editedIn()[0]}
                    <Button
                        tone="quiet"
                        density="compact"
                        onClick={() => {
                            props.onClose?.();
                            void openInstructionSets();
                        }}
                    >
                        {t("agentBundlesTab.memoryBundles")}
                    </Button>
                    {editedIn()[1]}
                </p>
                <Show when={props.onClose}>
                    {(close) => (
                        <div class="agent-primitive-modal-actions">
                            <CloseButton text={t("agentBundlesTab.close")} onClick={() => close()()} />
                        </div>
                    )}
                </Show>
            </div>
        </div>
    );
};

AgentBundlesTab.displayName = "AgentBundlesTab";
