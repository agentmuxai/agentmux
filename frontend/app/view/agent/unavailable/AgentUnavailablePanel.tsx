// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentUnavailablePanel — the one panel for "this agent can't take a turn".
 *
 * Presentational: it draws the resolved `AgentUnavailableView` and calls the handlers in its actions.
 * The one decision it makes is layout: the title and sentence read as one block with the close at its top right, and
 * the actions sit on one row under it, the primary first. A wide pane shows every secondary on that row, a medium one
 * keeps one labelled secondary, and a narrow or very narrow one keeps the primary and folds the rest into "More". The
 * width is measured on the pane's own box, so it follows the zoom it is drawn at (the pane's and the chrome's) and the tiers are the spec's pane widths.
 *
 * Spec: docs/specs/SPEC_AGENT_UNAVAILABLE_PANEL_2026_12_12.md §5, §7.
 */

import { Button, CloseButton, Menu, TextInput, type MenuEntry } from "@/app/element/ui";
import { Show, createMemo, createSignal, createUniqueId, onCleanup, onMount, For, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { clockTime } from "@/store/muxbus-delivery";
import {
    layoutZoom,
    panelTier,
    splitActions,
    contentWidth,
    type AgentUnavailableView,
    type CloudProjectForm,
    type UnavailableAction,
    type UnavailableDescriptor,
} from "./agent-unavailable";
import "./AgentUnavailablePanel.scss";

interface AgentUnavailablePanelProps {
    view: AgentUnavailableView;
}

/**
 * The panel's first block: the sigil, the bold title and the sentence read as one run of text across the full width,
 * with the close at the top right. Nothing here takes a column of its own, so the sentence never wraps in a strip.
 */
function PanelHead(props: {
    titleId: string;
    sentenceId: string;
    descriptor: UnavailableDescriptor;
    close?: UnavailableAction;
}): JSX.Element {
    return (
        <div class="agent-unavailable-head">
            <p class="agent-unavailable-lead">
                <span class="agent-unavailable-sigil" aria-hidden="true">
                    {props.descriptor.sigil}
                </span>{" "}
                <span class="agent-unavailable-title" id={props.titleId}>
                    {props.descriptor.title}
                </span>{" "}
                <span class="agent-unavailable-sentence" id={props.sentenceId}>
                    {props.descriptor.sentence}
                    <Show when={props.descriptor.sentenceSuffix}>
                        {" "}
                        <span class="agent-unavailable-suffix">{props.descriptor.sentenceSuffix}</span>
                    </Show>
                </span>
            </p>
            <Show when={props.close}>
                {(action) => (
                    <CloseButton
                        size="sm"
                        class="agent-unavailable-close"
                        label={action().label}
                        onClick={(e) => action().onClick(e)}
                    />
                )}
            </Show>
        </div>
    );
}

/** The "N messages waiting" chip and, when it is open, the messages themselves. */
function PanelWaitingHeld(props: { view: AgentUnavailableView }): JSX.Element {
    const [heldOpen, setHeldOpen] = createSignal(false);
    return (
        <>
            <Show when={props.view.waiting > 0}>
                <div class="agent-unavailable-waiting">
                    <Button
                        density="compact"
                        tone="quiet"
                        aria-expanded={heldOpen()}
                        onClick={() => setHeldOpen((was) => !was)}
                    >
                        {t("unavailable.waiting", { count: props.view.waiting })}
                    </Button>
                </div>
            </Show>

            <Show when={heldOpen() && props.view.held.length > 0}>
                <div class="agent-unavailable-held" role="group" aria-label={t("unavailable.held.title")}>
                    <div class="agent-unavailable-held-head">
                        <span>{t("unavailable.held.title")}</span>
                        <Show when={props.view.onSendNow}>
                            {(sendNow) => (
                                <Button density="compact" icon="paper-plane" onClick={() => sendNow()()}>
                                    {t("unavailable.action.sendNow")}
                                </Button>
                            )}
                        </Show>
                    </div>
                    <For each={props.view.held}>
                        {(msg) => (
                            <div class="agent-unavailable-held-item" data-held-id={msg.id}>
                                <pre>{msg.text}</pre>
                                <span class="agent-unavailable-held-time" aria-live="off">
                                    {clockTime(msg.heldAt)}
                                    {msg.unconfirmed ? ` ${t("heldInput.mayHaveGone")}` : ""}
                                </span>
                                <Button density="compact" tone="quiet" onClick={() => props.view.onCancelHeld(msg.id)}>
                                    {t("unavailable.action.cancel")}
                                </Button>
                            </div>
                        )}
                    </For>
                </div>
            </Show>
        </>
    );
}

/**
 * Antigravity's business route: the Google Cloud project to bill, typed here (a Workspace account's own plan is a starter
 * quota). It sits under the sentence, in the panel, and closes when the project is saved and the agent starts again.
 */
function PanelCloudProject(props: { form: CloudProjectForm }): JSX.Element {
    const [project, setProject] = createSignal("");
    const submit = (): void => {
        if (project().trim() && !props.form.busy) props.form.onSubmit(project());
    };
    return (
        <Show when={props.form.open}>
            <div class="agent-unavailable-cloud" role="group" aria-label={t("unavailable.cloud.label")} data-testid="unavailable-cloud-project">
                <label class="agent-unavailable-cloud-field">
                    <span>{t("unavailable.cloud.label")}</span>
                    <TextInput
                        autofocus
                        value={project()}
                        placeholder={t("unavailable.cloud.placeholder")}
                        disabled={props.form.busy}
                        maxlength={40}
                        spellcheck={false}
                        onInput={(e) => setProject(e.currentTarget.value)}
                        onKeyDown={(e) => {
                            if (e.key === "Enter") submit();
                            else if (e.key === "Escape") props.form.onCancel();
                        }}
                        data-testid="unavailable-cloud-project-input"
                    />
                </label>
                <p class="agent-unavailable-cloud-hint">{t("unavailable.cloud.hint")}</p>
                <div class="agent-unavailable-cloud-actions">
                    <Button density="compact" tone="accent" busy={props.form.busy} disabled={!project().trim() || props.form.busy} onClick={submit}>
                        {t("unavailable.cloud.use")}
                    </Button>
                    <Button density="compact" tone="neutral" disabled={props.form.busy} onClick={() => props.form.onCancel()}>
                        {t("unavailable.cloud.cancel")}
                    </Button>
                </div>
            </div>
        </Show>
    );
}

/** The action row: the primary, the tier's inline secondaries and "More" (the kit's Menu). */
function PanelActions(props: {
    view: AgentUnavailableView;
    inline: UnavailableAction[];
    more: UnavailableAction[];
}): JSX.Element {
    // "More" is the kit's own Menu, hung from its button: one anchored menu, keyboard-driven, the same as
    // every other menu in the app (SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md).
    const [menuAnchor, setMenuAnchor] = createSignal<HTMLElement>();
    // The menu closes before its row's action runs, so the button is kept for the row's own picker anchor.
    let moreButton: HTMLElement | undefined;
    /** The More button's own position, for a row whose action opens a picker of its own (Use an account…). */
    const moreAnchorEvent = (): MouseEvent | undefined => {
        if (!moreButton) return undefined;
        const r = moreButton.getBoundingClientRect();
        return new MouseEvent("click", { clientX: r.left, clientY: r.bottom });
    };
    const moreItems = createMemo<MenuEntry[]>(() =>
        props.more.map((a) => ({
            label: a.label,
            onSelect: () => a.onClick(moreAnchorEvent()),
            testId: `unavailable-more-${a.id}`,
        }))
    );

    const buttonFor = (action: () => UnavailableAction, primary = false): JSX.Element => (
        <Button
            density="compact"
            tone={primary ? "accent" : "neutral"}
            class="agent-unavailable-action"
            title={action().title ?? action().label}
            aria-label={action().title ?? action().label}
            disabled={action().disabled}
            data-operator-only={action().operatorOnly}
            onClick={(e) => action().onClick(e)}
        >
            <span class="agent-unavailable-action-text">{action().label}</span>
        </Button>
    );

    return (
        <div class="agent-unavailable-actions">
            <Show when={props.view.primary}>{(primary) => buttonFor(primary, true)}</Show>
            <For each={props.inline}>{(action) => buttonFor(() => action)}</For>
            <Show when={props.more.length > 0}>
                <Button
                    density="compact"
                    tone="neutral"
                    class="agent-unavailable-more"
                    title={t("unavailable.action.more")}
                    aria-haspopup="menu"
                    aria-expanded={menuAnchor() != null}
                    onClick={(e) => {
                        const el = (e.currentTarget as HTMLElement | null) ?? (e.target as HTMLElement);
                        moreButton = el;
                        setMenuAnchor(el);
                    }}
                >
                    <span class="agent-unavailable-action-text">{t("unavailable.action.more")}</span>
                </Button>
            </Show>
            <Show when={menuAnchor()}>
                {(anchor) => (
                    <Menu
                        anchor={anchor()}
                        items={moreItems()}
                        placement="bottom-end"
                        aria-label={t("unavailable.action.more")}
                        onClose={() => setMenuAnchor(undefined)}
                    />
                )}
            </Show>
        </div>
    );
}

/** The expanded Details: the exact reset, the raw code, the stderr tail and what Copy did. */
function PanelDetails(props: { descriptor: UnavailableDescriptor; copyState: AgentUnavailableView["copyState"] }): JSX.Element {
    const d = () => props.descriptor;
    return (
        <div class="agent-unavailable-details">
            <Show when={d().detail}>
                <p class="agent-unavailable-detail-text">{d().detail}</p>
            </Show>
            <Show when={d().resetExact}>
                <p class="agent-unavailable-detail-line">
                    <span class="agent-unavailable-detail-label">{t("unavailable.details.reset")}</span>
                    <span>{d().resetExact}</span>
                </p>
            </Show>
            <Show when={d().codeLine}>
                <p class="agent-unavailable-detail-line">
                    <span class="agent-unavailable-detail-label">{t("unavailable.details.code")}</span>
                    <code class="agent-unavailable-code">{d().codeLine}</code>
                </p>
            </Show>
            <Show when={d().rawDetail}>
                <p class="agent-unavailable-detail-text">{d().rawDetail}</p>
            </Show>
            <Show when={d().stderrTail}>
                <pre class="agent-unavailable-stderr">{d().stderrTail}</pre>
            </Show>
            <Show when={props.copyState !== "idle"}>
                <p class="agent-unavailable-copy" aria-live="polite">
                    {t(props.copyState === "copied" ? "unavailable.copy.copied" : "unavailable.copy.failed")}
                </p>
            </Show>
        </div>
    );
}

/** The computed CSS `zoom` of `el` and each ancestor up to and including `pane`, innermost first. */
function zoomsUpTo(el: HTMLElement, pane: HTMLElement): Array<number | undefined> {
    const out: Array<number | undefined> = [];
    for (let node: HTMLElement | null = el; node; node = node.parentElement) {
        out.push(Number.parseFloat(getComputedStyle(node).getPropertyValue("zoom")) || undefined);
        if (node === pane) break;
    }
    return out;
}

export function AgentUnavailablePanel(props: AgentUnavailablePanelProps): JSX.Element {
    const titleId = createUniqueId();
    const sentenceId = createUniqueId();
    const [width, setWidth] = createSignal(0);
    let root: HTMLDivElement | undefined;

    onMount(() => {
        if (!root) return;
        // The tiers are the spec's pane widths, so measure the pane (the panel is the pane minus its
        // margins, ~16 px): a 520 px pane reads medium, not narrow, and a 640 px one wide. CSS `zoom` scales the box, and the
        // pane is laid out at 1/zoom of the width it shows at, so the zoom is divided out: the product of the
        // CSS zoom of the panel and its ancestors up to the pane (the pane's, times the chrome's the controls below the
        // conversation are drawn at), else the factor the pane publishes. A 520 px pane at 200% is 260 px of content and
        // reads narrow, not wide; a 400 px pane at 150% chrome zoom is 267 px and reads narrow too.
        const pane = (root.closest(".agent-view-zoomed") ?? root.closest(".agent-view") ?? root) as HTMLElement;
        const measure = () => {
            const visual = pane.getBoundingClientRect().width || root?.getBoundingClientRect().width || 0;
            const published = Number.parseFloat(getComputedStyle(pane).getPropertyValue("--agent-pane-zoom")) || 1;
            setWidth(contentWidth(visual, layoutZoom(zoomsUpTo(root, pane), published)));
        };
        measure();
        const ro = new ResizeObserver(measure);
        ro.observe(pane);
        onCleanup(() => ro.disconnect());
    });

    const tier = createMemo(() => panelTier(width() || 9999));
    const d = () => props.view.descriptor;
    const closeAction = createMemo(() => props.view.actions.find((a) => a.close));
    const secondaries = createMemo(() => props.view.actions.filter((a) => a.id !== props.view.primary?.id && !a.close));
    const split = createMemo(() =>
        splitActions(tier(), { ...d(), primary: props.view.primary?.id, secondaries: secondaries().map((a) => a.id) })
    );
    const inline = createMemo(() => secondaries().filter((a) => split().inline.includes(a.id)));
    const more = createMemo(() => secondaries().filter((a) => split().more.includes(a.id)));

    return (
        <div
            ref={root}
            class={`agent-unavailable-panel agent-unavailable-panel--${d().tone} agent-unavailable-panel--${tier()}`}
            role="status"
            aria-live="polite"
            aria-labelledby={titleId}
            aria-describedby={sentenceId}
            data-kind={d().kind}
        >
            <PanelHead titleId={titleId} sentenceId={sentenceId} descriptor={d()} close={closeAction()} />

            <PanelWaitingHeld view={props.view} />

            <Show when={props.view.refused}>
                <div class="agent-unavailable-note" role="alert">
                    {props.view.refused}
                </div>
            </Show>

            <Show when={props.view.cloudProject}>{(form) => <PanelCloudProject form={form()} />}</Show>

            <Show when={props.view.primary || inline().length > 0 || more().length > 0}>
                <PanelActions view={props.view} inline={inline()} more={more()} />
            </Show>

            <Show when={props.view.expanded}>
                <PanelDetails descriptor={d()} copyState={props.view.copyState} />
            </Show>
        </div>
    );
}

AgentUnavailablePanel.displayName = "AgentUnavailablePanel";
