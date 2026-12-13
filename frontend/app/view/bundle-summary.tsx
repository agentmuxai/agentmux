// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// BundleSummaryPanel — a read-only summary of a bundle or an identity, with a
// link to where it's managed (PR 5 of
// docs/specs/archive/SPEC_BUNDLE_MANAGEMENT_2026_05_22.md, §5 decision 3, put
// all bundle editing in one place; today that's Memory → Bundles, and
// Connectors → Accounts for identities). Its callers show it, they don't edit.
//
// This panel is CRUD-free: it shows a short pointer explaining that
// bundles are app-wide data managed in one place, plus a "Manage in
// Memory" button that opens Memory → Bundles (Connectors → Accounts
// for accounts).
//
// Per-agent bundle resolution — DATA GAP, CLOSED (2026-08-15) for the one
// live remaining consumer. `view: "identity"` blocks stopped rendering
// this panel entirely back in Armory Phase 5
// (SPEC_ARMORY_PHASE5_CONSOLIDATION_AND_SKILL_SEEDING_2026_07_13.md §1.3
// — see `identity-pane-view.tsx`). An optional `agentId` prop, threaded
// from the block's own `meta.agentId` the way `identityPaneTab` does,
// shows one agent's bundle: when present, this resolves the
// agent's OWN dedicated ABF bundle via `AgentDefinition.memory_id`
// (ARCHITECTURE_MANDATORY_ABF_RETHINK_2026_08_14.md §3.1 — the
// definition-level, readonly-after-creation binding, not the
// per-instance-launch `AgentInstance.memory_id` the original DATA GAP
// note below was written against) and shows its name + provider inline,
// with an "Edit in Memory" link. `agentId` absent
// (or resolution still in flight / failed) degrades to the original
// context-free pointer-only form — unchanged for every OTHER caller of
// this component and for legacy blocks with no agent context at all.
//
// `view: "identity"` blocks are themselves legacy — no live UI flow creates
// them anymore (superseded by Connectors → Accounts). The old `view: "memory"` bundle-summary pane is
// gone: that id is the Memory pane now
// (SPEC_RENAME_KNOWLEDGE_TO_MEMORY_2026_10_06.md §3.3).

import { createMemo, createResource, Show, type JSX } from "solid-js";

import { openConnectors, openInstructionSets } from "@/app/store/section-panes";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { useAgentDefinitions } from "@/app/view/agent/components/AgentPicker";
import { PROVIDERS } from "@/app/view/agent/providers/catalog";

import "./bundle-summary.scss";
import { Button } from "@/app/element/ui";
import { PlaceText } from "@/app/element/PlaceLink";
import { t } from "@/app/i18n/i18n";

interface BundleSummaryPanelProps {
    /** "Identity" | "Bundle" — drives the heading + copy. */
    kind: "Identity" | "Bundle";
    /** The agent this panel's block belongs to, if any (`meta.agentId`) —
     *  see the module doc comment above. `undefined` renders the original
     *  context-free pointer-only form. */
    agentId?: string;
}

export const BundleSummaryPanel = (props: BundleSummaryPanelProps): JSX.Element => {
    const [agents] = useAgentDefinitions();
    const boundBundleId = createMemo(() => {
        const id = props.agentId;
        if (!id) return undefined;
        const bundleId = agents().find((a) => a.id === id)?.memory_id;
        return bundleId || undefined;
    });
    // createResource re-fetches whenever boundBundleId() changes (agent
    // switches, or the list finishes loading and a previously-undefined
    // id resolves to a real one).
    const [boundBundle] = createResource(boundBundleId, (id) =>
        RpcApi.GetBundleCommand(TabRpcClient, { id }).catch(() => undefined),
    );
    // Identity items are accounts; the config
    // collections are "Bundles" (ABF names only the file format). `title` is
    // the heading; `sentenceLabel` reads naturally
    // in running prose below.
    const identity = () => props.kind === "Identity";
    const title = () => (identity() ? t("bundleSummary.title.identity") : t("bundleSummary.title.bundle"));

    return (
        <div class="bundle-summary">
            <div class="bundle-summary-inner">
                <h2 class="bundle-summary-title">{title()}</h2>

                <Show when={props.agentId && boundBundle()}>
                    {(bundle) => (
                        <div class="bundle-summary-bound">
                            <p class="bundle-summary-bound-label">{t("bundleSummary.ownBundle")}</p>
                            <p class="bundle-summary-bound-name">{bundle().name}</p>
                            <Show when={bundle().provider}>
                                <p class="bundle-summary-bound-provider">
                                    {t("bundleSummary.suggestedFor", {
                                        provider: PROVIDERS[bundle().provider ?? ""]?.displayName ?? bundle().provider ?? "",
                                    })}
                                </p>
                            </Show>
                        </div>
                    )}
                </Show>
                <Show when={props.agentId && boundBundleId() && !boundBundle.loading && !boundBundle()}>
                    <p class="bundle-summary-body bundle-summary-hint">
                        {t("bundleSummary.loadFailed")}
                    </p>
                </Show>
                <Show when={props.agentId && agents().length > 0 && !boundBundleId()}>
                    <p class="bundle-summary-body bundle-summary-hint">
                        {t("bundleSummary.noOwnBundle")}
                    </p>
                </Show>

                <p class="bundle-summary-body">
                    <PlaceText k={identity() ? "bundleSummary.body.identity" : "bundleSummary.body.bundle"} />
                </p>
                <p class="bundle-summary-body bundle-summary-hint">
                    {identity() ? t("bundleSummary.moved.identity") : t("bundleSummary.moved.bundle")}
                </p>
                <Button
                    tone="accent"
                    class="bundle-summary-btn"
                    onClick={() => void (props.kind === "Identity" ? openConnectors("accounts") : openInstructionSets())}
                >
                    {t(
                        props.agentId && boundBundle()
                            ? identity()
                                ? "bundleSummary.editInConnectors"
                                : "bundleSummary.editInMemory"
                            : identity()
                              ? "bundleSummary.manageInConnectors"
                              : "bundleSummary.manageInMemory",
                    )}
                </Button>
            </div>
        </div>
    );
};

BundleSummaryPanel.displayName = "BundleSummaryPanel";
