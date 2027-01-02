// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory pane's opening view, laid out as the Drone's (drone-landing.tsx): "My factories" as cards, then the
// templates (Blank is one of them).

import { Rich } from "@/app/i18n/rich";
import { createEffect, createMemo, createSignal, type JSX, Show } from "solid-js";

import { FilterInput, SectionHeader, Select } from "@/app/element/ui";
import { Card } from "@/app/element/ui/Card";
import { CardGrid } from "@/app/element/ui/CardGrid";
import { t } from "@/app/i18n/i18n";
import { TemplateArt } from "@/app/view/art/TemplateArt";
import { matchesEveryWord } from "@/app/util/fuzzysearch";

import { stagesOfBoard } from "../kanban/kanban-stages";
import type { KanbanBoardInfo } from "../kanban/kanban-types";
import { stageEmoji } from "./factory-emoji";
import { FactoryTemplateLook, useFactoryTemplates, type FactoryTemplateOption } from "./factory-templates";
import { factoriesUsed } from "./factory-used";

import "./factory-screens.scss";

export function FactoryHome(props: {
    factories: KanbanBoardInfo[];
    onOpen: (slug: string) => void;
    onMade: (slug: string, summary: string) => void;
    /** A new factory was asked for: bring the templates into view, then say so. */
    atTemplates?: boolean;
    onAtTemplates?: () => void;
}) {
    let templatesSection: HTMLElement | undefined;
    createEffect(() => {
        if (!props.atTemplates) return;
        // After this frame: the pane may be switching to this section.
        requestAnimationFrame(() => {
            templatesSection?.scrollIntoView?.({ block: "start" });
            props.onAtTemplates?.();
        });
    });
    const [query, setQuery] = createSignal("");
    const [looking, setLooking] = createSignal<string | null>(null);
    const { templates, failed } = useFactoryTemplates();
    const [sort, setSort] = createSignal("recent");
    const mine = createMemo(() => {
        const used = factoriesUsed();
        return props.factories
            .filter((b) => matchesEveryWord(query(), b.name))
            .sort((a, b) => (sort() === "recent" ? (used[b.slug] ?? 0) - (used[a.slug] ?? 0) : 0) || a.name.localeCompare(b.name));
    });
    const offered = createMemo(() => templates().filter((x) => matchesEveryWord(query(), x.name, x.purpose)));
    const stepsOf = (board: KanbanBoardInfo) =>
        stagesOfBoard(board)
            .map((s) => stageEmoji(s.id, s.name))
            .join(" → ");

    const templateCard = (template: FactoryTemplateOption): JSX.Element => (
        <Card
            // Blank has no picture, as the Drone's Blank card has none.
            icon={template.id === "blank" ? undefined : <TemplateArt id={template.id} class="factory-home__art" />}
            title={template.name}
            subtitle={template.purpose}
            meta={[<span>{t("factory.home.steps", { count: template.stages.length })}</span>, <span>{t("factory.home.checks", { count: template.gate_count })}</span>]}
            selected={looking() === template.id}
            onSelect={() => setLooking(looking() === template.id ? null : template.id)}
        />
    );

    return (
        <div class="factory-home drone-landing">
            <div class="drone-landing-bar">
                <FilterInput value={query()} onInput={setQuery} placeholder={t("factory.home.filter")} />
                <Select
                    value={sort()}
                    onChange={setSort}
                    ariaLabel={t("drone.landing.sort")}
                    options={[
                        { value: "recent", label: t("drone.landing.sortRecent") },
                        { value: "name", label: t("drone.landing.sortName") },
                    ]}
                />
            </div>
            <p class="drone-landing-ask">
                <Rich k="factory.home.ask" />
            </p>
            <section class="drone-landing-section" aria-label={t("factory.home.mine")}>
                <SectionHeader variant="group" title={t("factory.home.mine")} />
                <Show when={props.factories.length > 0} fallback={<p class="factory-home__hint">{t("factory.what")}</p>}>
                    <CardGrid
                        items={mine()}
                        keyOf={(b) => b.slug}
                        minCardWidth={240}
                        ariaLabel={t("factory.home.mine")}
                        renderCard={(board) => <Card title={board.name} subtitle={stepsOf(board)} onSelect={() => props.onOpen(board.slug)} />}
                    />
                </Show>
            </section>
            <section class="drone-landing-section" ref={(el) => (templatesSection = el)} aria-label={t("factory.home.templates")}>
                <SectionHeader variant="group" title={t("factory.home.templates")} />
                <Show when={failed()}>
                    <p class="factory-home__hint">{t("factory.templatesFailed")}</p>
                </Show>
                <CardGrid
                    items={offered()}
                    keyOf={(x) => x.id}
                    minCardWidth={240}
                    ariaLabel={t("factory.home.templates")}
                    selectedKey={looking()}
                    onClose={() => setLooking(null)}
                    renderDetail={(template) => <FactoryTemplateLook template={template} onMade={props.onMade} onBack={() => setLooking(null)} />}
                    renderCard={templateCard}
                />
            </section>
        </div>
    );
}
