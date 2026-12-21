// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Drone pane's landing view: cards, never the canvas. "My drones" on top (each card opens that drone's canvas), the
// templates below (a card opens its settings form under its row; making the copy opens the copy, switched off, on the
// canvas), and a Blank card for one empty Agent step. A template is never edited in place and never run from here.
// docs/specs/SPEC_DRONE_AGENT_FIRST_2026_12_05.md §6b.
// reactive-coverage: one-shot the templates are read when the view opens and again from the answer to each approval; the drones and their cards follow the model, which reads them again on every `drones:changed`

import { createMemo, createSignal, For, Show, type JSX } from "solid-js";

import { Button, FilterInput, Select, SectionHeader } from "@/app/element/ui";
import { Card } from "@/app/element/ui/Card";
import { CardGrid } from "@/app/element/ui/CardGrid";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";
import { formatTimeAgo } from "@/util/format-time";
import { makeIconClass } from "@/util/util";
import { ArtPicture } from "@/app/view/art/ArtGlyph";
import { TemplateApproval } from "@/app/view/warden-jobs/job-template-approval";
import type { DroneCardInfo } from "@/types/rpc/DroneCardInfo";
import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import type { JobTemplateInfo } from "@/types/rpc/JobTemplateInfo";

import {
    BLANK_CARD,
    droneStatus,
    isDevelopmentTemplate,
    madeBy,
    runWord,
    shownDrones,
    startsOn,
    startsOnIcon,
    templateMatches,
    templateStatus,
    touchClass,
    touches,
    type DroneSort,
} from "./drone-landing-cards";
import type { DroneViewModel } from "./drone-model";
import { TemplateForm, usePicker } from "./drone-template-picker";

/** What a card of the Templates grid is: a template, or the Blank one. */
type TemplateCard = { key: string; info: JobTemplateInfo | null };

/** A new drone on the canvas with one empty Agent step to build from. */
function startBlank(model: DroneViewModel): void {
    model.newDrone();
    model.addNode("agent", { x: 80, y: 80 });
}

/** What a "My drones" card says under its description: when it last ran and who made it. */
function droneMeta(d: DroneDefinition, info: DroneCardInfo | undefined): JSX.Element[] {
    const ran = info?.last_run;
    const by = madeBy(info);
    // A run in progress has not ended: it says so, rather than a time it did not end at.
    const lastRun = !ran
        ? t("drone.landing.neverRan")
        : ran.status === "running"
          ? t("drone.landing.runningNow")
          : t("drone.landing.ran", { when: formatTimeAgo(ran.ended_at || d.updated_at), how: runWord(ran.status) });
    const out = [<span>{droneStatus(info).label}</span>, <span>{lastRun}</span>];
    if (by) out.push(<span>{t("drone.landing.madeBy", { agent: by })}</span>);
    return out;
}

/** The "My drones" cards, or what a drone is when there are none yet. */
const MyDrones = (p: { model: DroneViewModel; query: () => string; sort: () => DroneSort }): JSX.Element => {
    const m = p.model;
    const shown = createMemo(() => shownDrones(m.listAtom(), m.cardsAtom(), p.query(), p.sort()));
    return (
        <section class="drone-landing-section" aria-label={t("drone.landing.mine")} data-testid="drone-landing-mine">
            <SectionHeader variant="group" title={t("drone.landing.mine")} />
            <Show
                when={m.listAtom().length > 0}
                fallback={
                    <div class="drone-landing-empty">
                        <ArtPicture />
                        <p class="drone-landing-explain" data-testid="drone-landing-empty">
                            <Rich k="drone.landing.empty" />
                        </p>
                    </div>
                }
            >
                <Show when={shown().length > 0} fallback={<p class="drone-landing-explain">{t("drone.landing.noMatch")}</p>}>
                    <CardGrid
                        items={shown()}
                        keyOf={(d) => d.id}
                        minCardWidth={240}
                        ariaLabel={t("drone.landing.mine")}
                        renderCard={(d) => {
                            const info = () => m.cardsAtom()[d.id];
                            return (
                                <Card
                                    title={d.name || t("drone.landing.untitled")}
                                    subtitle={d.description || t("drone.landing.steps", { count: d.graph.nodes.length })}
                                    status={droneStatus(info())}
                                    meta={droneMeta(d, info())}
                                    onSelect={() => void m.openDrone(d.id)}
                                />
                            );
                        }}
                    />
                </Show>
            </Show>
        </section>
    );
};

/** One template's card: what it does, what starts it, what it touches, whether it asks first. */
const TemplateCardView = (p: { card: TemplateCard; open: boolean; onSelect: () => void }): JSX.Element => {
    const info = () => p.card.info;
    return (
        <Show
            when={info()}
            fallback={
                <Card
                    title={t("drone.landing.blank")}
                    subtitle={t("drone.landing.blankHint")}
                    meta={[
                        <span>
                            <i class={makeIconClass("hand", false)} aria-hidden="true" /> {t("drone.landing.starts.manual")}
                        </span>,
                    ]}
                    onSelect={p.onSelect}
                    data-testid="drone-landing-blank"
                />
            }
        >
            {(i) => (
                <Card
                    title={i().manifest?.name ?? i().id}
                    subtitle={i().manifest?.description ?? i().error ?? ""}
                    status={templateStatus(i())}
                    meta={[
                        <span class="drone-meta-trigger">
                            <i class={makeIconClass(startsOnIcon(i()), false)} aria-hidden="true" /> {startsOn(i())}
                        </span>,
                        <For each={touches(i())}>{(x) => <span class={touchClass(x)}>{x}</span>}</For>,
                    ]}
                    selected={p.open}
                    onSelect={p.onSelect}
                    data-testid={`drone-landing-template-${i().id}`}
                />
            )}
        </Show>
    );
};

/** The Templates grids: the general ones and Blank, then the ones about developing AgentMux, folded away. */
const Templates = (p: { model: DroneViewModel; query: () => string }): JSX.Element => {
    const picker = usePicker({ model: p.model, onClose: () => {} });
    const [showDev, setShowDev] = createSignal(false);
    const matching = createMemo(() => picker.templates().filter((i) => templateMatches(i, p.query())));
    const general = createMemo<TemplateCard[]>(() => [
        ...matching().filter((i) => !isDevelopmentTemplate(i)).map((info) => ({ key: info.id, info })),
        { key: BLANK_CARD, info: null },
    ]);
    const development = createMemo<TemplateCard[]>(() => matching().filter(isDevelopmentTemplate).map((info) => ({ key: info.id, info })));
    const openKey = () => picker.approving()?.id ?? picker.chosen()?.id ?? null;

    const select = (card: TemplateCard) => {
        if (card.info === null) return startBlank(p.model);
        if (openKey() === card.key) {
            picker.cancelApproval();
            picker.back();
            return;
        }
        picker.cancelApproval();
        picker.back();
        if (card.info.state === "approved") void picker.makeAtOnce(card.info);
        else if (card.info.state === "needs_approval" || card.info.state === "changed") picker.setApproving(card.info);
    };
    const close = () => {
        picker.cancelApproval();
        picker.back();
    };
    const detail = (card: TemplateCard): JSX.Element => (
        <Show when={card.info}>
            {(info) => (
                <>
                    <Show when={picker.approving()?.id === card.key}>
                        <div data-operator-only="">
                            <TemplateApproval info={info()} busy={picker.busy()} error={null} onApprove={() => void picker.approve()} onCancel={close} />
                        </div>
                    </Show>
                    <Show when={picker.chosen()?.id === card.key}>
                        <TemplateForm
                            info={info()}
                            values={picker.values()}
                            errors={picker.errors()}
                            busy={picker.busy()}
                            onChange={(key, value) => picker.setValues({ ...picker.values(), [key]: value })}
                            onMake={() => void picker.make()}
                            onBack={close}
                        />
                    </Show>
                </>
            )}
        </Show>
    );
    const grid = (items: () => TemplateCard[], label: string) => (
        <CardGrid
            items={items()}
            keyOf={(c) => c.key}
            minCardWidth={240}
            ariaLabel={label}
            selectedKey={openKey()}
            onClose={close}
            renderDetail={detail}
            renderCard={(card) => <TemplateCardView card={card} open={openKey() === card.key} onSelect={() => select(card)} />}
        />
    );
    return (
        <section class="drone-landing-section" aria-label={t("drone.landing.templates")} data-testid="drone-landing-templates">
            <SectionHeader variant="group" title={t("drone.landing.templates")} />
            <p class="drone-landing-hint">
                <Rich k="drone.landing.templatesHint" />
            </p>
            <Show when={picker.failure()}>
                {(message) => (
                    <div class="drone-templates-error" role="alert">
                        {message()}
                    </div>
                )}
            </Show>
            <Show when={!picker.loading()} fallback={<p class="drone-landing-explain">{t("drone.templates.loading")}</p>}>
                {grid(general, t("drone.landing.templates"))}
                <Show when={development().length > 0}>
                    <Button tone="quiet" density="compact" class="drone-landing-dev-toggle" aria-expanded={showDev()} onClick={() => setShowDev(!showDev())}>
                        {t(showDev() ? "drone.landing.devHide" : "drone.landing.devShow", { count: development().length })}
                    </Button>
                    <Show when={showDev()}>{grid(development, t("drone.landing.dev"))}</Show>
                </Show>
            </Show>
            <p class="drone-landing-note">
                <Rich k="drone.landing.note" />
            </p>
        </section>
    );
};

/** The pane's opening view. */
export const DroneLanding = (p: { model: DroneViewModel }): JSX.Element => {
    const [query, setQuery] = createSignal("");
    const [sort, setSort] = createSignal<DroneSort>("recent");
    return (
        <div class="drone-landing" data-testid="drone-landing" style={{ zoom: p.model.zoom() }}>
            <div class="drone-landing-bar">
                <FilterInput value={query()} onInput={setQuery} placeholder={t("drone.landing.filter")} testId="drone-landing-filter" />
                <Select
                    value={sort()}
                    onChange={(v) => setSort(v as DroneSort)}
                    ariaLabel={t("drone.landing.sort")}
                    options={[
                        { value: "recent", label: t("drone.landing.sortRecent") },
                        { value: "name", label: t("drone.landing.sortName") },
                    ]}
                />
            </div>
            <p class="drone-landing-ask" data-testid="drone-landing-ask">
                <Rich k="drone.landing.askAgent" />
            </p>
            <Show when={p.model.errorAtom()}>
                <div class="drone-error" role="alert">
                    {p.model.errorAtom()}
                </div>
            </Show>
            <MyDrones model={p.model} query={query} sort={sort} />
            <Templates model={p.model} query={query} />
        </div>
    );
};
