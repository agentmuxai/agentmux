// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// PROTOTYPE: the Factory pane's opening view, laid out as the Drone's (drone-landing.tsx): "My factories" as cards, then the
// templates and a Blank card.

import { createMemo, createSignal, Show, type JSX } from "solid-js";

import { FilterInput, SectionHeader } from "@/app/element/ui";
import { Card } from "@/app/element/ui/Card";
import { CardGrid } from "@/app/element/ui/CardGrid";
import { t } from "@/app/i18n/i18n";
import { TemplateArt } from "@/app/view/art/TemplateArt";

import { stagesOfBoard } from "../kanban/kanban-stages";
import type { KanbanBoardInfo } from "../kanban/kanban-types";
import { FactoryTemplateLook, useFactoryTemplates, type FactoryTemplateOption } from "./factory-templates";

import "./factory-screens.scss";

type TemplateCard = { key: string; template: FactoryTemplateOption | null };

const BLANK = "blank";

export function FactoryHome(props: { factories: KanbanBoardInfo[]; onOpen: (slug: string) => void; onMade: (slug: string, summary: string) => void }) {
    const [query, setQuery] = createSignal("");
    const [looking, setLooking] = createSignal<string | null>(null);
    const [blankNote, setBlankNote] = createSignal(false);
    const { templates, failed } = useFactoryTemplates();
    const matches = (text: string) => text.toLowerCase().includes(query().trim().toLowerCase());
    const mine = createMemo(() => props.factories.filter((b) => matches(b.name)));
    const offered = createMemo<TemplateCard[]>(() => [
        ...templates()
            .filter((x) => matches(`${x.name} ${x.purpose}`))
            .map((template) => ({ key: template.id, template })),
        { key: BLANK, template: null },
    ]);
    const stepsOf = (board: KanbanBoardInfo) =>
        stagesOfBoard(board)
            .map((s) => s.name)
            .join(" → ");

    const templateCard = (card: TemplateCard): JSX.Element => (
        <Show
            when={card.template}
            fallback={<Card title="Blank" subtitle="Start with no steps and add your own." onSelect={() => setBlankNote(!blankNote())} selected={blankNote()} />}
        >
            {(template) => (
                <Card
                    icon={<TemplateArt id={template().id} class="factory-home__art" />}
                    title={template().name}
                    subtitle={template().purpose}
                    meta={[<span>{template().stages.length} steps</span>, <span>{template().gate_count} checks</span>]}
                    selected={looking() === card.key}
                    onSelect={() => setLooking(looking() === card.key ? null : card.key)}
                />
            )}
        </Show>
    );

    return (
        <div class="factory-home">
            <div class="factory-home__bar">
                <FilterInput value={query()} onInput={setQuery} placeholder="Filter factories" />
            </div>
            <section aria-label="My factories">
                <SectionHeader variant="group" title="My factories" />
                <Show when={props.factories.length > 0} fallback={<p class="factory-home__hint">{t("factory.what")}</p>}>
                    <CardGrid
                        items={mine()}
                        keyOf={(b) => b.slug}
                        minCardWidth={240}
                        ariaLabel="My factories"
                        renderCard={(board) => <Card title={board.name} subtitle={stepsOf(board)} onSelect={() => props.onOpen(board.slug)} />}
                    />
                </Show>
            </section>
            <section aria-label="Templates">
                <SectionHeader variant="group" title="Templates" />
                <Show when={failed()}>
                    <p class="factory-home__hint">{t("factory.templatesFailed")}</p>
                </Show>
                <CardGrid
                    items={offered()}
                    keyOf={(c) => c.key}
                    minCardWidth={240}
                    ariaLabel="Templates"
                    selectedKey={looking()}
                    onClose={() => setLooking(null)}
                    renderDetail={(card) => (
                        <Show when={card.template}>
                            {(template) => <FactoryTemplateLook template={template()} onMade={props.onMade} onBack={() => setLooking(null)} />}
                        </Show>
                    )}
                    renderCard={templateCard}
                />
                <Show when={blankNote()}>
                    <p class="factory-home__hint" role="status">
                        Blank is not built yet. It would open a new factory with no steps.
                    </p>
                </Show>
            </section>
        </div>
    );
}
