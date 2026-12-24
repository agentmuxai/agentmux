// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Picking a factory template and reading a factory's ledger, in the Factory pane
// (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3.2, §3.4, §4, §5).
// `FactoryTemplateOptions` is the reusable picker list (the first-run offer reuses it with its own
// click handling); `FactoryNewPanel` is the pane's create flow on top of it; `FactoryLedgerList`
// renders one board's change ledger, with an Undo per change once the pane wires the undo command.
//
// reactive-coverage: one-shot the template list is reference data read when the picker opens; the
// panel mounts afresh on every open, so a template added or edited meanwhile shows on the next
// open, and the create/ledger reads refresh through the pane's own paths.

import { createSignal, For, onMount, Show } from "solid-js";

import { Button, CloseButton, Pill, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import english from "@/app/i18n/locales/en.json";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { TemplateArt } from "@/app/view/art/TemplateArt";
import { focusOnOpen } from "@/util/focusutil";

import { FactoryTemplateFlow } from "./factory-flow";
import { chooseFactoryOffer, whileFactoryIsMade } from "./factory-offer-state";

import "./factory-template-options.scss";

/** One template as `factory.templates` lists it (the generated stub's row shape). */
export type FactoryTemplateOption = Awaited<ReturnType<typeof RpcApi.FactoryTemplatesCommand>>["templates"][number];

/** One board's ledger as `factory.ledger` returns it (the generated stub's shapes). */
export type FactoryLedgerData = Awaited<ReturnType<typeof RpcApi.FactoryLedgerCommand>>;
export type FactoryLedgerChange = FactoryLedgerData["changes"][number];

/** The meta line under a template's purpose: its stages in flow order and how many gates stand between them. */
function templateMetaLine(template: FactoryTemplateOption): string {
    const stages = template.stages.map((s) => s.name).join(" → ");
    const gates = t(template.gate_count === 1 ? "factory.templateGates.one" : "factory.templateGates.other", { count: template.gate_count });
    return stages ? `${stages} · ${gates}` : gates;
}

/**
 * The template rows a person picks a factory type from: name, purpose, stages and gates, with a
 * Preview mark on templates still settling (their staffing stays off until their own tool ships).
 * Presentational — the caller owns what a pick does.
 */
export function FactoryTemplateOptions(props: { templates: FactoryTemplateOption[]; pickedId?: string | null; onPick: (id: string) => void }) {
    return (
        <div class="factory-template-options" role="group" aria-label={t("factory.templateListLabel")}>
            <For each={props.templates}>
                {(template) => (
                    <Button
                        tone="quiet"
                        class={`factory-template-option${props.pickedId === template.id ? " factory-template-option--picked" : ""}`}
                        pressed={props.pickedId === template.id}
                        aria-label={`${template.name}. ${template.purpose}`}
                        onClick={() => props.onPick(template.id)}
                    >
                        <TemplateArt id={template.id} />
                        <span class="factory-template-option__text">
                            <span class="factory-template-option__name">
                                {template.name}
                                <Show when={template.preview}>
                                    <Pill>{t("factory.templatePreview")}</Pill>
                                </Show>
                            </span>
                            <span class="factory-template-option__purpose">{template.purpose}</span>
                            <span class="factory-template-option__meta">{templateMetaLine(template)}</span>
                        </span>
                    </Button>
                )}
            </For>
        </div>
    );
}

/** The template list and its loading/error state, fetched once on mount. */
export function useFactoryTemplates() {
    const [templates, setTemplates] = createSignal<FactoryTemplateOption[]>([]);
    const [failed, setFailed] = createSignal(false);
    onMount(() => {
        void Promise.resolve()
            .then(() => RpcApi.FactoryTemplatesCommand(TabRpcClient, {}))
            .then((res) => setTemplates(res.templates ?? []))
            .catch(() => setFailed(true));
    });
    return { templates, failed };
}

/** Make a factory from a template, staffing nobody: making one never starts agents (§3.2, §3.5). */
export async function createFactoryFromTemplate(templateId: string, name: string): Promise<{ slug: string; summary: string }> {
    const res = await RpcApi.FactoryCreateCommand(TabRpcClient, { template: templateId, name: name.trim() || undefined, staff: "none" });
    // Wherever it was made from, the one-time card is done with: its board must not open under "Set up a factory".
    chooseFactoryOffer();
    return { slug: res.board.slug, summary: res.summary };
}

/** What a person who never saw a factory needs about one template: the four answers, when the app has words for it. */
function FactoryExplanation(props: { id: string }) {
    const parts = () => (`factory.explain.${props.id}.in` in english ? (["in", "stages", "waits", "out"] as const) : []);
    return (
        <Show when={parts().length > 0}>
            <dl class="factory-look__explain">
                <For each={parts()}>
                    {(part) => (
                        <>
                            <dt>{t(`factory.explain.${part}`)}</dt>
                            <dd>{t(`factory.explain.${props.id}.${part}`)}</dd>
                        </>
                    )}
                </For>
            </dl>
        </Show>
    );
}

/** For this long after a template opens, "Create this factory" ignores a press: the second click of a double-click lands then. */
export const MAKE_GUARD_MS = 600;

/**
 * One template, looked at before anything is made: its flow as a chart, then the question whether to create it. Nothing is sent
 * or made until "Create this factory" is pressed, and creating starts no agent (the Drone pane's "New from a template" works
 * this way).
 */
export function FactoryTemplateLook(props: { template: FactoryTemplateOption; onMade: (slug: string, summary: string) => unknown; onBack: () => void }) {
    const opened = Date.now();
    const [name, setName] = createSignal(props.template.name);
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);

    const make = () => {
        if (busy() || Date.now() - opened < MAKE_GUARD_MS) return;
        setBusy(true);
        setError(null);
        void whileFactoryIsMade(createFactoryFromTemplate(props.template.id, name()).then(({ slug, summary }) => props.onMade(slug, summary)))
            .catch((err: unknown) => setError(err instanceof Error ? err.message : String(err)))
            .finally(() => setBusy(false));
    };

    return (
        <section
            // The view takes the focus, not a button, so a held or repeated Enter makes nothing.
            ref={(el) => focusOnOpen(el)}
            class="factory-look"
            tabIndex={-1}
            aria-label={props.template.name}
            onKeyDown={(e) => {
                if (e.key !== "Escape" || busy()) return;
                e.stopPropagation();
                e.preventDefault();
                props.onBack();
            }}
        >
            <h4 class="factory-look__name">
                {props.template.name}
                <Show when={props.template.preview}>
                    <Pill>{t("factory.templatePreview")}</Pill>
                </Show>
            </h4>
            <p class="factory-look__text">{props.template.purpose}</p>
            <p class="factory-look__makes">{t("factory.look.makes", { count: props.template.stages.length })}</p>
            <FactoryTemplateFlow id={props.template.id} stages={props.template.stages} />
            <FactoryExplanation id={props.template.id} />
            <div class="factory-look__ask">
                <p class="factory-look__question">{t("factory.look.question", { name: props.template.name })}</p>
                <TextInput
                    density="compact"
                    placeholder={t("factory.factoryName")}
                    aria-label={t("factory.factoryName")}
                    value={name()}
                    onInput={(e) => setName(e.currentTarget.value)}
                />
                <div class="factory-look__actions">
                    <Button tone="accent" density="compact" busy={busy()} disabled={busy()} onClick={make}>
                        {busy() ? t("factory.creating") : t("factory.look.make")}
                    </Button>
                    <Button tone="quiet" density="compact" disabled={busy()} onClick={() => props.onBack()}>
                        {t("factory.look.back")}
                    </Button>
                </div>
                <Show when={error()}>
                    <p class="factory-look__error" role="alert">
                        {t("factory.createFailed", { error: error() ?? "" })}
                    </p>
                </Show>
            </div>
        </section>
    );
}

/**
 * The pane's "From a template" panel: look at a template, then make the factory from it. Making gives it a board, its stages and
 * its checkpoints and records the change in the board's ledger; the caller then shows the new board.
 */
export function FactoryNewPanel(props: { onCreated: (slug: string, summary: string) => void; onClose: () => void }) {
    const { templates, failed } = useFactoryTemplates();
    const [pickedId, setPickedId] = createSignal<string | null>(null);
    const picked = () => templates().find((next) => next.id === pickedId());

    return (
        <section class="factory-new" aria-label={t("factory.newFactory")}>
            <div class="factory-new__head">
                <h3>{t("factory.newFactoryTitle")}</h3>
                <CloseButton label={t("factory.closePicker")} onClick={props.onClose} />
            </div>
            <Show
                when={picked()}
                keyed
                fallback={
                    <>
                        <p class="factory-new__hint">{t("factory.what")}</p>
                        <p class="factory-new__hint">{t("factory.pickTemplateHint")}</p>
                        <Show when={failed()} fallback={<FactoryTemplateOptions templates={templates()} onPick={setPickedId} />}>
                            <p class="factory-new__error">{t("factory.templatesFailed")}</p>
                        </Show>
                    </>
                }
            >
                {(template) => <FactoryTemplateLook template={template} onMade={props.onCreated} onBack={() => setPickedId(null)} />}
            </Show>
        </section>
    );
}

/**
 * One board's factory ledger (§3.4): where the factory came from, then each change with who did it
 * and when, newest first as the server lists them. Renders nothing for a board with no factory
 * record and no changes. An Undo button appears on a change only when the caller wires undo and
 * the change can still be undone; a refused undo comes back as `undoError` (the server's reasons).
 */
export function FactoryLedgerList(props: { data: FactoryLedgerData | null; onUndo?: (changeId: string) => Promise<void>; undoError?: string | null }) {
    const data = () => props.data;
    const changes = () => data()?.changes ?? [];
    const [undoingId, setUndoingId] = createSignal<string | null>(null);
    const undo = (changeId: string) => {
        if (!props.onUndo || undoingId()) return;
        setUndoingId(changeId);
        void Promise.resolve(props.onUndo(changeId)).finally(() => setUndoingId(null));
    };
    return (
        <Show when={(data()?.factory ?? null) !== null || changes().length > 0}>
            <section class="factory-ledger" aria-label={t("factory.ledger")}>
                <h3>{t("factory.ledger")}</h3>
                <Show when={data()?.factory}>
                    {(factory) => <p class="factory-ledger__from">{t("factory.ledgerFrom", { template: factory().template, version: factory().version })}</p>}
                </Show>
                <Show when={props.undoError}>
                    <p class="factory-ledger__error" role="alert">
                        {props.undoError}
                    </p>
                </Show>
                <ul class="factory-ledger__list">
                    <For each={changes()}>
                        {(change) => (
                            <li class="factory-ledger__entry">
                                <span class="factory-ledger__summary">{change.summary}</span>
                                <span class="factory-ledger__who">
                                    {/* The server records the person's own console clicks with actor kind "operator" (and an empty actor name). */}
                                    {change.actor_kind === "person" || change.actor_kind === "operator" ? t("factory.ledgerYou") : change.actor} · {new Date(change.at).toLocaleString()}
                                    <Show when={change.undone}>
                                        <span class="factory-ledger__undone"> · {t("factory.ledgerUndone")}</span>
                                    </Show>
                                </span>
                                <Show when={props.onUndo && change.undoable && !change.undone}>
                                    <Button density="compact" tone="quiet" icon="rotate-left" busy={undoingId() === change.id} disabled={undoingId() !== null} onClick={() => undo(change.id)}>
                                        {t("factory.undo")}
                                    </Button>
                                </Show>
                            </li>
                        )}
                    </For>
                </ul>
            </section>
        </Show>
    );
}
