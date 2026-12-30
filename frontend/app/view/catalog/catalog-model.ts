// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * CatalogModel — the shared skeleton of the two Armory catalog view models
 * (McpCatalogModel, SkillCatalogModel): list + create/edit/delete plus
 * binding a global row to an agent, over the window-scoped `*.catalog.*`
 * MuxAPI, refreshing on their own cross-window `*:changed` event. The RPC
 * surface and draft shape stay in the thin adapters (a
 * {@link CatalogAdapter}); what is not shared — who a row reaches, MCP's
 * preset gallery — also stays adapter-side. Rows are global by
 * construction: only is_global rows are listed/created/edited.
 */

import { createMemo, createSignal, type Accessor } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { sortByLastUsed } from "@/app/view/agent/agent-recency";
import { TabRpcClient } from "@/app/store/rpc-util";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { onMuxEvent } from "@/app/store/mps";
import type { MuxEventPayloads } from "@/app/store/mps-events.generated";
import type { AgentDefinition } from "@/app/store/rpc-api";

/** The RPC calls and draft plumbing one catalog needs from the shared model. */
interface CatalogAdapter<Item extends { id: string; bound_count: number }, Draft extends { name: string }, Row extends { id: string }> {
    /** The cross-window event that refreshes the catalog (`mcp:changed`, `skills:changed`). */
    changedEvent: keyof MuxEventPayloads;
    /** Prefix of the load-failure message (`Failed to load …`). */
    loadFailedPrefix: string;
    list(): Promise<Item[]>;
    upsert(draft: Draft): Promise<{ id: string }>;
    remove(id: string): Promise<void>;
    bind(itemId: string, agentId: string): Promise<void>;
    unbind(itemId: string, agentId: string): Promise<void>;
    emptyDraft(): Draft;
    draftFrom(row: Row): Draft;
    /** One more draft check after the name, as the message to show, or null when the draft may save. */
    validateDraft?(draft: Draft): string | null;
    /** Whether the row is bound to the agent (the catalog only counts binds; each agent is asked). */
    isBoundTo(item: Item, agentId: string): Promise<boolean>;
}

export abstract class CatalogModel<Item extends { id: string; bound_count: number }, Draft extends { id?: string; name: string }, Row extends { id: string }> {
    // Cross-window reactivity (SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02.md).
    private unsubChanged: () => void;

    private _items = createSignal<Item[]>([]);
    itemsAtom: Accessor<Item[]> = this._items[0];
    private setItems = this._items[1];

    private _selectedId = createSignal<string | null>(null);
    selectedIdAtom: Accessor<string | null> = this._selectedId[0];
    setSelectedId = this._selectedId[1];

    private _draft = createSignal<Draft | null>(null);
    draftAtom: Accessor<Draft | null> = this._draft[0];
    private setDraftSignal = this._draft[1];
    // Wrapped because Solid's setter will not take a generic Draft (it may be a function type); drafts
    // are always plain objects here, and every caller passes a value.
    setDraft = (draft: Draft | null): void => {
        this.setDraftSignal(() => draft);
    };

    private _saving = createSignal<boolean>(false);
    savingAtom: Accessor<boolean> = this._saving[0];
    private setSaving = this._saving[1];

    private _error = createSignal<string | null>(null);
    errorAtom: Accessor<string | null> = this._error[0];
    setError = this._error[1];

    // The bind picker's agent options and current pick (#1960 gap #3).
    private _agents = createSignal<AgentDefinition[]>([]);
    agentsAtom: Accessor<AgentDefinition[]> = this._agents[0];
    private setAgents = this._agents[1];

    private _bindAgentId = createSignal<string>("");
    bindAgentIdAtom: Accessor<string> = this._bindAgentId[0];
    setBindAgentId = this._bindAgentId[1];

    // Bumped on every successful refresh, so a view derived from the catalog
    // (who a row is bound to) reloads when a bind or unbind lands, even one
    // that leaves the count unchanged.
    private _revision = createSignal(0);
    revisionAtom: Accessor<number> = this._revision[0];
    private setRevision = this._revision[1];

    selectedAtom: Accessor<Item | null>;

    constructor(protected readonly adapter: CatalogAdapter<Item, Draft, Row>) {
        this.selectedAtom = createMemo(() => {
            const id = this.selectedIdAtom();
            if (!id) return null;
            return this.itemsAtom().find((item) => item.id === id) ?? null;
        });
        void this.refresh();
        void this.loadAgents();
        const stops = [onMuxEvent(adapter.changedEvent, () => void this.refresh()), onReconnectRefresh(() => void this.refresh())];
        this.unsubChanged = () => stops.forEach((stop) => stop());
    }

    async refresh(): Promise<void> {
        try {
            const list = await this.adapter.list();
            this.setItems(list);
            this.setRevision((n) => n + 1);
            this.setError(null);
        } catch (e) {
            this.setError(`${this.adapter.loadFailedPrefix}: ${(e as Error).message ?? e}`);
        }
    }

    // Best-effort: a failure disables binding, not viewing/editing.
    async loadAgents(): Promise<void> {
        try {
            const agents = await RpcApi.ListAgentDefinitionsCommand(TabRpcClient);
            this.setAgents(sortByLastUsed(agents, (a) => a.name));
        } catch {
            this.setAgents([]);
        }
    }

    async bindToAgent(itemId: string, agentId: string): Promise<void> {
        if (!agentId) {
            this.setError("Pick an agent to bind to.");
            return;
        }
        this.setError(null);
        try {
            await this.adapter.bind(itemId, agentId);
            await this.refresh();
        } catch (e) {
            this.setError(`Bind failed: ${(e as Error).message ?? e}`);
        }
    }

    async unbindFromAgent(itemId: string, agentId: string): Promise<void> {
        this.setError(null);
        try {
            await this.adapter.unbind(itemId, agentId);
            await this.refresh();
        } catch (e) {
            this.setError(`Unbind failed: ${(e as Error).message ?? e}`);
        }
    }

    /** The agents a row is bound to, name-sorted (each asked through the
     *  adapter; one that can't be asked is left out). */
    protected async probeBoundAgents(item: Item): Promise<{ id: string; name: string }[]> {
        if (item.bound_count === 0) return [];
        const bound = await Promise.all(
            this.agentsAtom().map(async (agent) => {
                try {
                    return (await this.adapter.isBoundTo(item, agent.id)) ? { id: agent.id, name: agent.name } : null;
                } catch {
                    return null;
                }
            }),
        );
        return bound.filter((a) => a !== null).sort((a, b) => a.name.localeCompare(b.name));
    }

    handleSelect(row: Row): void {
        this.setError(null);
        this.setDraft(null);
        this.setSelectedId(row.id);
    }

    /** The row the edit started on, as the form shows it: a save over a different one is refused once. */
    private opened: string | null = null;

    /** Open the form on `draft`, which is what `unsaved` compares with. */
    protected openDraft(draft: Draft): void {
        this.opened = JSON.stringify(draft);
        this.setDraft(draft);
    }

    /** The form holds something it did not open with. Reactive. */
    unsaved(): boolean {
        const draft = this.draftAtom();
        return !!draft && JSON.stringify(draft) !== this.opened;
    }

    startNew(): void {
        this.setError(null);
        this.openDraft(this.adapter.emptyDraft());
        this.setSelectedId(null);
    }

    startEdit(row: Row): void {
        this.setError(null);
        this.openDraft(this.adapter.draftFrom(row));
        this.setSelectedId(row.id);
    }

    cancelDraft(): void {
        this.setDraft(null);
        this.setError(null);
    }

    async saveDraft(): Promise<void> {
        const draft = this.draftAtom();
        if (!draft) return;
        if (!draft.name.trim()) {
            this.setError("Name is required.");
            return;
        }
        const invalid = this.adapter.validateDraft?.(draft);
        if (invalid) {
            this.setError(invalid);
            return;
        }
        this.setSaving(true);
        this.setError(null);
        try {
            const id = (draft as { id?: string }).id;
            if (id) {
                const current = (await this.adapter.list()).find((item) => item.id === id);
                const now = current ? JSON.stringify(this.adapter.draftFrom(current as unknown as Row)) : null;
                if (now !== this.opened) {
                    this.opened = now;
                    this.setError(t("form.changedElsewhere"));
                    return;
                }
            }
            const saved = await this.adapter.upsert(draft);
            await this.refresh();
            this.setDraft(null);
            this.setSelectedId(saved.id);
        } catch (e) {
            this.setError(`Save failed: ${(e as Error).message ?? e}`);
        } finally {
            this.setSaving(false);
        }
    }

    async deleteItem(id: string): Promise<void> {
        this.setError(null);
        try {
            await this.adapter.remove(id);
            if (this.selectedIdAtom() === id) this.setSelectedId(null);
            // An unsaved edit of another row, or a new one, stays.
            if (this.draftAtom()?.id === id) this.setDraft(null);
            await this.refresh();
        } catch (e) {
            this.setError(`Delete failed: ${(e as Error).message ?? e}`);
        }
    }

    dispose(): void {
        this.unsubChanged();
    }
}
