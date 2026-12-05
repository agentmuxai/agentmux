// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import clsx from "clsx";
import { createContext, createSignal, createUniqueId, type JSX, onCleanup, Show, useContext } from "solid-js";
import { Tooltip } from "@/app/element/tooltip";

import "./ui.scss";

interface FieldContextValue {
    /** The id the control inside should take, so the label points at it. */
    id: string;
    labelId: string;
    describedBy: () => string | undefined;
    invalid: () => boolean;
    /**
     * In a `compact` Field with a text label: the heading, for a text control to show as its ghost text. Undefined
     * elsewhere, so a control never takes a placeholder from a Field that keeps its label row.
     */
    placeholder: () => string | undefined;
    /**
     * A text control calls this while it lives: the Field then hides its label row (the heading is the control's ghost
     * text). A control that cannot show ghost text (a switch, a select) does not, and the heading stays beside it.
     */
    registerGhost: () => void;
}

const FieldContext = createContext<FieldContextValue>();

/** For controls: the enclosing `Field`'s wiring, if there is one. */
export function useField(): FieldContextValue | undefined {
    return useContext(FieldContext);
}

export interface FieldProps {
    label: JSX.Element;
    /** Shown on the label's line, after it, outside the `<label>` (a status such as "Saved": the control's name stays the label). */
    adornment?: JSX.Element;
    /** Shown under the label: what the setting does. */
    description?: JSX.Element;
    /** Shown under the control: a short note on the value. */
    hint?: JSX.Element;
    /** Shown under the control in the error colour; marks the control invalid. */
    error?: string;
    /**
     * `inline` (default): text left, control right, stacking when narrow. `compact`: one line. A text control shows the
     * label as its ghost text, any other control keeps the label beside it, and the description moves into an
     * instant hover (on the row, on keyboard focus, and by tapping the small info mark): see
     * `.claude/skills/ui-form-fields`.
     */
    layout?: "inline" | "stacked" | "compact";
    /** Id for the control. Generated when omitted. */
    id?: string;
    class?: string;
    children: JSX.Element;
}

/**
 * A labelled row: label and description, plus one control. Controls from
 * element/ui/ inside it pick up its id, `aria-describedby` and invalid
 * state on their own.
 */
export function Field(props: FieldProps): JSX.Element {
    const generated = createUniqueId();
    const id = () => props.id ?? `ui-field-${generated}`;
    const labelId = `ui-field-label-${generated}`;
    const descriptionId = `ui-field-desc-${generated}`;
    const hintId = `ui-field-hint-${generated}`;
    const errorId = `ui-field-error-${generated}`;

    const compact = () => props.layout === "compact";
    const labelText = () => (typeof props.label === "string" ? props.label : undefined);
    const [ghosts, setGhosts] = createSignal(0);
    /** Whether the heading is the control's ghost text: a text control is in a compact Field whose label is plain text. */
    const ghosted = () => compact() && ghosts() > 0 && labelText() !== undefined;

    const describedBy = () => {
        const ids = [
            props.description != null && descriptionId,
            props.hint != null && hintId,
            props.error && errorId,
        ].filter(Boolean);
        return ids.length > 0 ? ids.join(" ") : undefined;
    };

    const context: FieldContextValue = {
        get id() {
            return id();
        },
        labelId,
        describedBy,
        invalid: () => !!props.error,
        placeholder: () => (compact() ? labelText() : undefined),
        registerGhost: () => {
            setGhosts((n) => n + 1);
            onCleanup(() => setGhosts((n) => n - 1));
        },
    };

    // Compact: the explanation (and, once the ghost text is gone, the heading) shows in a hover with no delay, on the row,
    // on keyboard focus inside it, and while the info mark is pinned open by a tap.
    let root: HTMLDivElement | undefined;
    const [focused, setFocused] = createSignal(false);
    const [pinned, setPinned] = createSignal(false);
    const [filled, setFilled] = createSignal(false);
    const refreshFilled = () => {
        const text = root?.querySelector<HTMLInputElement | HTMLTextAreaElement>(
            "textarea, input:not([type=checkbox]):not([type=radio]):not([type=range]):not([type=hidden])"
        );
        setFilled(!!text && text.value !== "");
    };
    const heading = () => ghosted() && filled();
    const hasTip = () => props.description != null || heading();

    return (
        <Show
            when={compact()}
            fallback={
                <div class={clsx("ui-field", `ui-field--${props.layout ?? "inline"}`, props.class)}>
                    <div class="ui-field-text">
                        <Show
                            when={props.adornment != null}
                            fallback={
                                <label class="ui-field-label" id={labelId} for={id()}>
                                    {props.label}
                                </label>
                            }
                        >
                            <div class="ui-field-label-row">
                                <label class="ui-field-label" id={labelId} for={id()}>
                                    {props.label}
                                </label>
                                {props.adornment}
                            </div>
                        </Show>
                        <Show when={props.description != null}>
                            <div class="ui-field-description" id={descriptionId}>
                                {props.description}
                            </div>
                        </Show>
                    </div>
                    <div class="ui-field-control">
                        <FieldContext.Provider value={context}>{props.children}</FieldContext.Provider>
                        <Show when={props.hint != null}>
                            <div class="ui-field-hint" id={hintId}>
                                {props.hint}
                            </div>
                        </Show>
                        <Show when={props.error}>
                            <div class="ui-field-error" id={errorId}>
                                {props.error}
                            </div>
                        </Show>
                    </div>
                </div>
            }
        >
            <div
                ref={root}
                class={clsx("ui-field", "ui-field--compact", ghosted() && "ui-field--ghosted", props.class)}
                onFocusIn={() => {
                    refreshFilled();
                    setFocused(true);
                }}
                onFocusOut={(e) => {
                    if (e.relatedTarget instanceof Node && root?.contains(e.relatedTarget)) return;
                    setFocused(false);
                    setPinned(false);
                }}
                onInput={refreshFilled}
                onMouseEnter={refreshFilled}
            >
                <Tooltip
                    immediate
                    placement="top"
                    divClassName="ui-field-compact-anchor"
                    disable={!hasTip()}
                    forceOpen={hasTip() && (focused() || pinned())}
                    content={
                        <div class="ui-field-tip">
                            <Show when={heading()}>
                                <div class="ui-field-tip-title">{props.label}</div>
                            </Show>
                            <Show when={props.description != null}>
                                <div class="ui-field-tip-text">{props.description}</div>
                            </Show>
                        </div>
                    }
                >
                    <div class="ui-field-compact-row">
                        {/* The label names the control either way: visible beside a control that can't show ghost text,
                            hidden (still its accessible name) when the heading is the ghost text. */}
                        <label class={clsx("ui-field-label", ghosted() && "ui-field-label--sr")} id={labelId} for={id()}>
                            {props.label}
                        </label>
                        {props.adornment}
                        <div class="ui-field-control">
                            <FieldContext.Provider value={context}>{props.children}</FieldContext.Provider>
                        </div>
                        <Show when={props.description != null}>
                            {/* For a finger: a tap pins the hover open. Not a tab stop and hidden from a screen reader,
                                which has the description through aria-describedby. */}
                            <button
                                type="button"
                                class="ui-field-info"
                                tabindex="-1"
                                aria-hidden="true"
                                // A press must not move focus onto the mark: the row would count that as keyboard
                                // focus and keep the explanation open after the second tap un-pins it.
                                onMouseDown={(e) => e.preventDefault()}
                                onClick={() => setPinned((v) => !v)}
                            >
                                i
                            </button>
                        </Show>
                    </div>
                </Tooltip>
                <Show when={props.description != null}>
                    <div class="ui-field-description ui-field-description--sr" id={descriptionId}>
                        {props.description}
                    </div>
                </Show>
                <Show when={props.hint != null}>
                    <div class="ui-field-hint" id={hintId}>
                        {props.hint}
                    </div>
                </Show>
                <Show when={props.error}>
                    <div class="ui-field-error" id={errorId}>
                        {props.error}
                    </div>
                </Show>
            </div>
        </Show>
    );
}
