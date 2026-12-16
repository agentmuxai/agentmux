// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Memory: what agents know and carry. Global Memory (instructions composed into
// every agent's startup file), each agent's Personal Memory, and Skills.

import { createEffect, createSignal, Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { DreamMetricsManager } from "@/app/view/dreams/dream-metrics-manager";
import { DreamsManager } from "@/app/view/dreams/dreams-manager";
import { HistoryLayerManager } from "@/app/view/dreams/history-layer-manager";
import { GlobalBundleManager } from "@/app/view/global-bundle/global-bundle-manager";
import { NativeMemoryManager } from "@/app/view/native-memory/native-memory-manager";
import { MEMORY_SECTIONS, MEMORY_VIEW, type MemorySection } from "@/app/store/section-panes";
import { SectionPaneModel, SectionPaneView, sectionPaneSpec } from "@/app/view/section-pane/section-pane";
import { SkillManager } from "@/app/view/skill/skill-manager";

/**
 * Built the first time the section is shown, then kept like the others: every section of the pane is mounted, and opening
 * Memory on Global must not count every agent's memory (the first look of the day does that) or read an agent's history.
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
    dreams: () => <DreamsManager />,
    history: (pane) => <LazySection pane={pane} section="history">{() => <HistoryLayerManager />}</LazySection>,
    metrics: (pane) => <LazySection pane={pane} section="metrics">{() => <DreamMetricsManager />}</LazySection>,
    skills: () => <SkillManager />,
});

/** A Memory pane's instance, loaded with the first one (memory.tsx). */
export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const model = new SectionPaneModel(ctx, MEMORY_SPEC);
    return {
        component: () => <SectionPaneView model={model} />,
        liveTitle: () => ({ text: `${t("deeplinks.views.memory")} · ${model.viewName()}` }),
    };
}
