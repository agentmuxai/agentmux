// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The "New agent" half of the picker: which card's panel is open, what was typed per harness, the Free / Local /
// Installed chips and the order of the cards, and the right-click Hide menu. Split out of AgentPicker.tsx
// (#13044 S6).

import { retiredProviderReason, supersededProvider } from "@/app/view/agent/providers/retired-providers";
import type { AgentDefinition } from "@/app/store/rpc-api";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { createMemo, createSignal, type Accessor } from "solid-js";
import { matchesFilters, type CardFilter, type FilterableCard } from "../defaults/provider-access-model";
import { createCreateDraft, type CreateDraft } from "./AgentCreateForm";
import type { InstallStates } from "./agent-picker-install";
import { orderTemplates } from "./agent-picker-order";
import { getProvider } from "../providers";

/**
 * A seeded template the New Agent grid offers. One on a harness that was removed, or that another has replaced, is not: this
 * only hides the template (the person's own agents on that harness stay in My Agents, with their history).
 */
function isOfferedTemplate(a: AgentDefinition): boolean {
    return a.is_seeded === 1 && !retiredProviderReason(a.provider) && !supersededProvider(a.provider);
}

/** Where a card's panel opens: under the New Agent cards, or under the Omarchy group's. One template shows in both. */
type TemplateGroup = "omarchy";

/** Which card's panel is open, and under which list; closing clears both. */
function createOpenPanel() {
    const [openTemplate, setOpenTemplate] = createSignal<string | null>(null);
    // Which list the open panel belongs to: null is the New Agent cards.
    const [openGroup, setOpenGroup] = createSignal<TemplateGroup | null>(null);
    const open = (templateId: string, group: TemplateGroup | null) => {
        setOpenTemplate(templateId);
        setOpenGroup(group);
    };
    const close = () => {
        setOpenTemplate(null);
        setOpenGroup(null);
    };
    return { openTemplate, openGroup, open, close };
}

/**
 * What was typed in each harness's new-agent panel, kept while the picker is open. A harness listed in two places (the New
 * Agent cards and the Omarchy group) has a draft for each: what one panel chose, such as a container, is not the other's.
 */
function createDrafts() {
    const drafts = new Map<string, CreateDraft>();
    const keyOf = (templateId: string, group: TemplateGroup | null) => `${group ?? ""}:${templateId}`;
    const draftFor = (template: AgentDefinition, group: TemplateGroup | null = null): CreateDraft => {
        const key = keyOf(template.id, group);
        let draft = drafts.get(key);
        if (!draft) {
            draft = createCreateDraft(template);
            drafts.set(key, draft);
        }
        return draft;
    };
    const forget = (templateId: string) => {
        for (const group of [null, "omarchy"] as const) drafts.delete(keyOf(templateId, group));
    };
    return { draftFor, forget };
}

/** What a card's right-click menu opens with. The selection is read now, before the menu takes focus. */
function menuAt(agent: AgentDefinition, evt: MouseEvent) {
    return { agent, x: evt.clientX, y: evt.clientY, selected: window.getSelection()?.toString() ?? "" };
}

export function createTemplates(d: {
    agents: Accessor<AgentDefinition[]>;
    install: Pick<InstallStates, "installState" | "checkInstalled">;
    clearNodejsError: () => void;
}) {
    const { agents } = d;
    const { installState, checkInstalled } = d.install;
    const setNodejsError = (_: null): void => d.clearNodejsError();
    const panel = createOpenPanel();
    const { openTemplate, openGroup } = panel;
    // The open panel is creating an agent: it can't close or move meanwhile.
    const [panelBusy, setPanelBusy] = createSignal(false);
    const { draftFor, forget } = createDrafts();

    const handleTemplateSelect = (agent: AgentDefinition, _evt?: MouseEvent | KeyboardEvent, group: TemplateGroup | null = null) => {
        if (panelBusy()) return;
        setNodejsError(null);
        if (openTemplate() === agent.id && openGroup() === group) {
            panel.close();
            return;
        }
        // `checkInstalled` resolves through the bundle (#2594); the mount-time
        // check has normally answered already.
        if (installState()[agent.id] === undefined) void checkInstalled(agent);
        panel.open(agent.id, group);
    };

    /** Escape or Cancel in the open panel; refused while it creates an agent. */
    const closePanel = (): boolean => {
        if (panelBusy()) return false;
        panel.close();
        return true;
    };

    /** The agent the panel's form created is launched (or stopped short): close its panel and forget what was typed. */
    const forgetTemplate = (templateId: string): void => {
        forget(templateId);
        if (openTemplate() === templateId) panel.close();
    };

    // Phase 2 (Q2 Decision Y — hide templates): right-click on a
    // template card opens a context menu with "Hide template". The
    // card disappears from the picker the next render after the RPC
    // resolves — `listagents` filters by `user_hidden` server-side,
    // and `agents:changed` (broadcast by the backend after hide)
    // refetches the list.
    //
    // Only seeded templates get this context menu — user-owned rows
    // belong to `MyAgentsList`, which has its own affordances and
    // never funnels through this handler.
    // The Hide menu is the kit Menu, opened at the pointer.
    const [templateMenu, setTemplateMenu] = createSignal<{ agent: AgentDefinition; x: number; y: number; selected: string } | null>(null);
    const handleTemplateContextMenu = (agent: AgentDefinition, evt: MouseEvent) => {
        evt.preventDefault();
        // The pane's own right-click menu is not wanted under this one.
        evt.stopPropagation();
        setTemplateMenu(menuAt(agent, evt));
    };
    const hideTemplate = (agent: AgentDefinition) => {
        void (async () => {
            try {
                await RpcApi.AgentDefHideCommand(TabRpcClient, { definition_id: agent.id });
            } catch (err) {
                // Rejected only for a row that is not a template, which this menu cannot reach; leave a trace.
                console.warn(`agentdefhide failed for ${agent.id}:`, err);
            }
        })();
    };

    // Phase 1 two-tier picker: partition the agent list into the
    // "+ New from template" tier (seeded templates) and the section
    // implicitly handled by `MyAgentsList` (user-owned, surfaced as
    // recent sessions via `ListRecentSessionsCommand`). The card grid
    // below the My Agents list renders only the templates tier.
    const templates = createMemo(() => agents().filter(isOfferedTemplate));
    // A to Z for a new person; the harnesses they use, then those installed, move up (agent-picker-order.ts). The installed
    // group applies once every check that can answer has, so the cards do not move under the cursor while they come in (a
    // template on a harness AgentMux does not know is never checked, and does not hold the others back).
    const checksAnswered = createMemo(() => templates().every((a) => installState()[a.id] !== undefined || !getProvider(a.provider)));
    const orderedTemplates = createMemo(() => orderTemplates(templates(), agents(), installState(), checksAnswered()));
    // The Free, Local and Installed chips above the cards narrow the grid (not remembered: a
    // filter that hides cards on its own next visit looks like cards disappearing).
    // SPEC_PROVIDER_CARD_TAGS_FREE_LOCAL_2026_10_29.md §6.
    const [cardFilters, setCardFilters] = createSignal<CardFilter[]>([]);
    const filterableCards = createMemo<FilterableCard[]>(() =>
        orderedTemplates().map((a) => ({ provider: a.provider, installed: installState()[a.id] }))
    );
    const installedKnown = createMemo(() => orderedTemplates().every((a) => installState()[a.id] !== undefined));
    // The card whose panel is open stays, so choosing a filter never closes what you are filling in.
    const shownTemplates = createMemo(() => {
        const selected = new Set(cardFilters());
        if (selected.size === 0) return orderedTemplates();
        const now = new Date();
        return orderedTemplates().filter(
            (a) =>
                a.id === openTemplate() ||
                matchesFilters({ provider: a.provider, installed: installState()[a.id] }, selected, now)
        );
    });

    return {
        openTemplate,
        openGroup,
        offered: templates,
        setPanelBusy,
        draftFor,
        handleTemplateSelect,
        closePanel,
        forgetTemplate,
        templateMenu,
        setTemplateMenu,
        handleTemplateContextMenu,
        hideTemplate,
        cardFilters,
        setCardFilters,
        filterableCards,
        installedKnown,
        shownTemplates,
    };
}

type Templates = ReturnType<typeof createTemplates>;
