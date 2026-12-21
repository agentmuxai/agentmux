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
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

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
                        <span class="factory-template-option__name">
                            {template.name}
                            <Show when={template.preview}>
                                <Pill>{t("factory.templatePreview")}</Pill>
                            </Show>
                        </span>
                        <span class="factory-template-option__purpose">{template.purpose}</span>
                        <span class="factory-template-option__meta">{templateMetaLine(template)}</span>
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

/** Create a factory from a template, staffing nobody: a person's own click never starts agents (§3.2, §3.5). */
export async function createFactoryFromTemplate(templateId: string, name: string): Promise<{ slug: string; summary: string }> {
    const res = await RpcApi.FactoryCreateCommand(TabRpcClient, { template: templateId, name: name.trim() || undefined, staff: "none" });
    return { slug: res.board.slug, summary: res.summary };
}

/**
 * The pane's "New factory" flow: pick a type, name it, create it. Creating makes the board, its
 * stages and its gates from the template and records the change in the board's ledger; the caller
 * then shows the new board.
 */
export function FactoryNewPanel(props: { onCreated: (slug: string, summary: string) => void; onClose: () => void }) {
    const { templates, failed } = useFactoryTemplates();
    const [pickedId, setPickedId] = createSignal<string | null>(null);
    const [name, setName] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);

    const pick = (id: string) => {
        setPickedId(id);
        setError(null);
        const template = templates().find((next) => next.id === id);
        if (template) setName(template.name);
    };

    const create = () => {
        const id = pickedId();
        if (!id || busy()) return;
        setBusy(true);
        setError(null);
        void createFactoryFromTemplate(id, name())
            .then(({ slug, summary }) => props.onCreated(slug, summary))
            .catch((err: unknown) => setError(err instanceof Error ? err.message : String(err)))
            .finally(() => setBusy(false));
    };

    return (
        <section class="factory-new" aria-label={t("factory.newFactory")}>
            <div class="factory-new__head">
                <h3>{t("factory.newFactoryTitle")}</h3>
                <CloseButton label={t("factory.closePicker")} onClick={props.onClose} />
            </div>
            <p class="factory-new__hint">{t("factory.pickTemplateHint")}</p>
            <Show when={failed()} fallback={<FactoryTemplateOptions templates={templates()} pickedId={pickedId()} onPick={pick} />}>
                <p class="factory-new__error">{t("factory.templatesFailed")}</p>
            </Show>
            <Show when={pickedId()}>
                <form
                    class="factory-new__create"
                    onSubmit={(e) => {
                        e.preventDefault();
                        create();
                    }}
                >
                    <TextInput
                        density="compact"
                        placeholder={t("factory.factoryName")}
                        aria-label={t("factory.factoryName")}
                        value={name()}
                        onInput={(e) => setName(e.currentTarget.value)}
                    />
                    <Button type="submit" density="compact" icon="plus" busy={busy()} disabled={busy()}>
                        {busy() ? t("factory.creating") : t("factory.createFactory")}
                    </Button>
                </form>
            </Show>
            <Show when={error()}>
                <p class="factory-new__error">{t("factory.createFailed", { error: error() ?? "" })}</p>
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
