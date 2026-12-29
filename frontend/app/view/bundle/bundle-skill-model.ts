// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * BundleSkillModel — view model for a bundle's Skills section (part of the
 * Bundle editor, bundle-manager.tsx), keyed by bundle_id.
 *
 * Binding an existing GLOBAL skill here gives it to every agent with this
 * bundle; a global skill nothing binds reaches no agent (composable model
 * v2, docs/specs/SPEC_BUNDLE_AS_CONTAINER_V2_2026_08_17.md). `addPrivate`
 * creates a brand-new private skill scoped to this bundle, which every agent
 * with the bundle also gets.
 */

import { createMemo, createSignal, type Accessor } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { onMuxEvent } from "@/app/store/mps";

import { WpsEvent } from "@/app/store/mps-events";
import type { SkillBundleListItem } from "@/types/rpc/SkillBundleListItem";
export class BundleSkillModel {
    readonly bundleId: string;

    private _skills = createSignal<SkillBundleListItem[]>([]);
    skillsAtom: Accessor<SkillBundleListItem[]> = this._skills[0];
    private setSkills = this._skills[1];

    private _selectedId = createSignal<string | null>(null);
    selectedIdAtom: Accessor<string | null> = this._selectedId[0];
    setSelectedId = this._selectedId[1];

    private _error = createSignal<string | null>(null);
    errorAtom: Accessor<string | null> = this._error[0];
    setError = this._error[1];

    private _adding = createSignal<boolean>(false);
    addingAtom: Accessor<boolean> = this._adding[0];
    setAdding = this._adding[1];

    selectedAtom: Accessor<SkillBundleListItem | null>;

    private unsubChanged: () => void;

    constructor(bundleId: string) {
        this.bundleId = bundleId;
        this.selectedAtom = createMemo(() => {
            const id = this.selectedIdAtom();
            if (!id) return null;
            return this.skillsAtom().find((s) => s.id === id) ?? null;
        });
        void this.refresh();
        const stops = [onMuxEvent(WpsEvent.SkillsChanged, () => void this.refresh()), onReconnectRefresh(() => void this.refresh())];
        this.unsubChanged = () => stops.forEach((stop) => stop());
    }

    async refresh(): Promise<void> {
        try {
            const list = await RpcApi.SkillCatalogListForBundleCommand(TabRpcClient, { bundle_id: this.bundleId });
            this.setSkills(list);
            this.setError(null);
        } catch (e) {
            this.setError(`Failed to load skills: ${(e as Error).message ?? e}`);
        }
    }

    handleSelect(skill: SkillBundleListItem): void {
        this.setError(null);
        this.setSelectedId(skill.id);
    }

    async bind(id: string): Promise<void> {
        this.setError(null);
        try {
            await RpcApi.SkillCatalogBindToBundleCommand(TabRpcClient, { bundle_id: this.bundleId, skill_id: id });
            await this.refresh();
        } catch (e) {
            this.setError(`Bind failed: ${(e as Error).message ?? e}`);
        }
    }

    async unbind(id: string): Promise<void> {
        this.setError(null);
        try {
            await RpcApi.SkillCatalogUnbindFromBundleCommand(TabRpcClient, { bundle_id: this.bundleId, skill_id: id });
            await this.refresh();
        } catch (e) {
            this.setError(`Unbind failed: ${(e as Error).message ?? e}`);
        }
    }

    /** Creates a NEW, PRIVATE skill scoped directly to this bundle — the
     *  functional path (see this class's doc comment).
     *
     *  Returns whether it succeeded (never throws — same "log to errorAtom,
     *  don't reject" convention as bind/unbind) so the caller can decide
     *  whether it's safe to clear its own form state. Since this never
     *  rejects, a `.then(() => clearForm())` would run unconditionally and
     *  discard what the user typed on a failed add (PR #2647). */
    async addPrivate(name: string, content: string): Promise<boolean> {
        this.setError(null);
        this.setAdding(true);
        try {
            await RpcApi.SkillCatalogUpsertForBundleCommand(TabRpcClient, {
                bundle_id: this.bundleId,
                name,
                // It has no trigger, so it is a skill the agent picks up by itself, not a slash command.
                skill_type: "agent-skill",
                content,
            });
            await this.refresh();
            return true;
        } catch (e) {
            this.setError(`Add failed: ${(e as Error).message ?? e}`);
            return false;
        } finally {
            this.setAdding(false);
        }
    }

    dispose(): void {
        this.unsubChanged();
    }
}
