// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Memory: what agents know and carry. Workspace instructions (Global Memory), each agent's Agent memory,
// Skills, the Dreams record, Pollination and Conversation history.

import { createEffect, createSignal, Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { DreamsManager } from "@/app/view/dreams/dreams-manager";
import { GlobalBundleManager } from "@/app/view/global-bundle/global-bundle-manager";
import { NativeMemoryManager } from "@/app/view/native-memory/native-memory-manager";
import { PollinationTab } from "@/app/view/pollination/pollination-tab";
import {
    MEMORY_DREAMS_GROUP_KEY,
    MEMORY_SECTION_KEY,
    MEMORY_SECTIONS,
    MEMORY_VIEW,
    memoryDreamsGroupOf,
    type MemorySection,
} from "@/app/store/section-panes";
import { SectionPaneModel, SectionPaneView, sectionPaneSpec } from "@/app/view/section-pane/section-pane";
import { SkillManager } from "@/app/view/skill/skill-manager";
import { ConversationHistoryManager } from "./conversation-history-manager";

/**
 * Built the first time the section is shown, then kept like the others: every section of the pane is mounted, and opening
 * Memory on Workspace instructions must not count every agent's memory (the first look of the day does that) or read an agent's history.
 */
function LazySection(props: { pane: SectionPaneModel<MemorySection>; section: MemorySection; children: () => JSX.Element }): JSX.Element {
    const [shown, setShown] = createSignal(false);
    createEffect(() => {
        if (props.pane.sectionAtom() === props.section) setShown(true);
    });
    return <Show when={shown()}>{props.children()}</Show>;
}

const MEMORY_SPEC = sectionPaneSpec<MemorySection>(MEMORY_VIEW, "Memory section", MEMORY_SECTIONS, {
    global: () => <GlobalBundleManager />,
    personal: (pane) => <NativeMemoryManager pane={pane} />,
    skills: () => <SkillManager />,
    dreams: (pane) => <DreamsManager pane={pane} />,
    pollination: () => <PollinationTab />,
    "conversation-history": (pane) => (
        <LazySection pane={pane} section="conversation-history">
            {() => <ConversationHistoryManager visible={pane.sectionAtom() === "conversation-history"} />}
        </LazySection>
    ),
});

/** A Memory pane's instance, loaded with the first one (memory.tsx). */
export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const model = new SectionPaneModel(ctx, MEMORY_SPEC);
    // Old History and Metrics section ids open Dreams at their group; write the canonical meta once so the tab and a
    // saved pane settle on Dreams.
    createEffect(() => {
        const raw = ctx.meta()?.[MEMORY_SECTION_KEY];
        const group = typeof raw === "string" ? memoryDreamsGroupOf(raw) : null;
        if (group !== null) void ctx.setMeta({ [MEMORY_SECTION_KEY]: "dreams", [MEMORY_DREAMS_GROUP_KEY]: group });
    });
    return {
        component: () => <SectionPaneView model={model} />,
        liveTitle: () => ({ text: `${t("deeplinks.views.memory")} · ${model.viewName()}` }),
    };
}
