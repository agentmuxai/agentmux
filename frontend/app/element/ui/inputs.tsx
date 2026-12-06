// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import clsx from "clsx";
import { createEffect, createSignal, Index, type JSX, on, onCleanup, onMount, Show, splitProps } from "solid-js";
import { focusOnOpen } from "@/util/focusutil";
import { useField } from "./Field";
import { densityClass, type UiDensity } from "./shared";

import "./ui.scss";

/** The id / describedby / invalid attributes a control takes from its Field. */
function fieldAttrs(explicitId: () => string | undefined, invalid: () => boolean | undefined = () => false) {
    const field = useField();
    return {
        id: () => explicitId() ?? field?.id,
        describedBy: () => field?.describedBy(),
        invalid: (): "true" | undefined => (invalid() || field?.invalid() ? "true" : undefined),
    };
}

/**
 * The ghost text a text control shows: its own `placeholder`, else the heading of a compact Field it sits in (which then
 * drops its label row: the control tells the Field it will show the heading). Registers once, when the control is made.
 */
function ghostText(explicit: () => string | undefined, detached: () => boolean | undefined = () => false): () => string | undefined {
    const field = detached() ? undefined : useField();
    if (field && explicit() === undefined) field.registerGhost();
    return () => explicit() ?? field?.placeholder();
}

// ── TextInput ─────────────────────────────────────────────────────────────────

export interface TextInputProps extends Omit<JSX.InputHTMLAttributes<HTMLInputElement>, "class" | "classList"> {
    density?: UiDensity;
    /**
     * `plain` drops the kit's look (`ui-input`: border, radius, padding, font) and keeps the rest: the
     * Field's id and description, `aria-invalid`, autofocus and ref. For a field in dense chrome or on a
     * custom surface whose own class draws it; a form field takes the kit look.
     */
    variant?: "plain";
    invalid?: boolean;
    /**
     * Don't take the enclosing Field's id and description: for one of
     * several inputs in a field (a key/value row), which would otherwise
     * share an id. Name it with `aria-label` instead.
     */
    detached?: boolean;
    class?: string;
}

export function TextInput(props: TextInputProps): JSX.Element {
    const [local, rest] = splitProps(props, ["density", "variant", "invalid", "detached", "class", "id", "type", "autofocus", "ref", "placeholder"]);
    const field = fieldAttrs(() => local.id, () => local.invalid);
    const ghost = ghostText(() => local.placeholder, () => local.detached);
    return (
        <input
            placeholder={ghost()}
            // The Field's description and invalid state, which an `aria-describedby` or `aria-invalid` of the caller's own replaces.
            aria-describedby={local.detached ? undefined : field.describedBy()}
            aria-invalid={field.invalid()}
            {...rest}
            // `autofocus` as an attribute only works at page load; focus for real.
            ref={(el) => {
                if (typeof local.ref === "function") (local.ref as (el: HTMLInputElement) => void)(el);
                if (local.autofocus) focusOnOpen(el);
            }}
            type={local.type ?? "text"}
            id={local.detached ? local.id : field.id()}
            class={clsx(local.variant !== "plain" && ["ui-input", densityClass(local.density)], local.class)}
        />
    );
}

// ── TextArea ──────────────────────────────────────────────────────────────────

export interface TextAreaProps extends Omit<JSX.TextareaHTMLAttributes<HTMLTextAreaElement>, "class" | "classList"> {
    density?: UiDensity;
    /** `plain`: no kit look, only the Field wiring (see TextInput). */
    variant?: "plain";
    invalid?: boolean;
    /** Monospace, for text where columns and characters matter (KEY=VALUE lines, code). */
    mono?: boolean;
    class?: string;
}

/** A multi-line text box in the line style of TextInput. */
export function TextArea(props: TextAreaProps): JSX.Element {
    const [local, rest] = splitProps(props, ["density", "variant", "invalid", "mono", "class", "id", "placeholder"]);
    const field = fieldAttrs(() => local.id, () => local.invalid);
    const ghost = ghostText(() => local.placeholder);
    return (
        <textarea
            placeholder={ghost()}
            aria-describedby={field.describedBy()}
            aria-invalid={field.invalid()}
            {...rest}
            id={field.id()}
            class={clsx(
                local.variant !== "plain" && ["ui-input", "ui-textarea", local.mono && "ui-textarea--mono", densityClass(local.density)],
                local.class
            )}
        />
    );
}

// ── NumberInput ───────────────────────────────────────────────────────────────

export interface NumberInputProps {
    value: number;
    onChange: (value: number) => void;
    min: number;
    max?: number;
    step: number;
    /** Must match what the setting stores. Default "float". */
    parse?: "int" | "float";
    /** Default 400ms. */
    debounceMs?: number;
    density?: UiDensity;
    disabled?: boolean;
    /** Its own id, for a second input in a field (the field's id and label belong to its first). */
    id?: string;
    /** Names the input when the field's label does not (that second input). */
    ariaLabel?: string;
    /**
     * Change it to show `value` again, replacing the text in the box, even when `value` has not changed:
     * for a typed number the owner corrected back to the stored one. The box keeps its focus and caret.
     */
    resyncKey?: unknown;
    class?: string;
}

/**
 * A number field that commits while you type, after a pause, and flushes on
 * blur. Out-of-range or unparsable values are dropped. This is
 * settings-controls.tsx's `NumberControl`, whose doc comment records why
 * 400ms and why blur-only commits were a bug
 * (SPEC_SETTINGS_LIVE_COMMIT_AND_TERMINAL_APPLY_GAPS_2026_09_22.md).
 */
export function NumberInput(props: NumberInputProps): JSX.Element {
    const field = fieldAttrs(() => props.id);
    const [local, setLocal] = createSignal(props.value);
    createEffect(() => setLocal(props.value));
    let input: HTMLInputElement | undefined;
    createEffect(
        on(
            () => props.resyncKey,
            () => {
                setLocal(props.value);
                // `local` may already equal `value` while the box holds text that did not parse.
                if (input) input.value = String(props.value);
            },
            { defer: true }
        )
    );
    let timer: ReturnType<typeof setTimeout> | null = null;
    onCleanup(() => {
        if (timer != null) clearTimeout(timer);
    });
    const parseVal = (raw: string) => (props.parse === "int" ? parseInt(raw, 10) : parseFloat(raw));
    const inRange = (v: number) => !isNaN(v) && v >= props.min && (props.max == null || v <= props.max);

    return (
        <input
            ref={input}
            type="number"
            id={field.id()}
            class={clsx("ui-input", densityClass(props.density), props.class)}
            aria-label={props.ariaLabel}
            aria-describedby={field.describedBy()}
            aria-invalid={field.invalid()}
            min={props.min}
            max={props.max}
            step={props.step}
            disabled={props.disabled}
            value={local()}
            onInput={(e) => {
                const v = parseVal(e.currentTarget.value);
                if (!isNaN(v)) setLocal(v);
                if (timer != null) clearTimeout(timer);
                timer = setTimeout(() => {
                    timer = null;
                    if (inRange(v)) props.onChange(v);
                }, props.debounceMs ?? 400);
            }}
            onBlur={(e) => {
                // Flush only a pending commit; one that already fired must not
                // fire a second time for the same value.
                if (timer == null) return;
                clearTimeout(timer);
                timer = null;
                const v = parseVal(e.currentTarget.value);
                if (inRange(v)) props.onChange(v);
            }}
        />
    );
}

// ── Select ────────────────────────────────────────────────────────────────────

export interface SelectOption {
    value: string;
    label: string;
    disabled?: boolean;
}

export interface SelectProps
    extends Omit<JSX.SelectHTMLAttributes<HTMLSelectElement>, "class" | "classList" | "onChange" | "value" | "children"> {
    /** The choices. Or pass `<option>` elements as children instead. */
    options?: SelectOption[];
    children?: JSX.Element;
    value: string;
    onChange: (value: string) => void;
    density?: UiDensity;
    disabled?: boolean;
    id?: string;
    ariaLabel?: string;
    class?: string;
}

/**
 * A native select with the line look when closed. The open list is drawn by
 * the OS; `color-scheme` in theme.scss keeps it on the right palette.
 */
export function Select(props: SelectProps): JSX.Element {
    const [local, rest] = splitProps(props, ["options", "children", "value", "onChange", "density", "id", "ariaLabel", "class"]);
    const field = fieldAttrs(() => local.id);
    let el!: HTMLSelectElement;
    // Options given as children are not there yet when `value` is first set on the element, so the browser
    // falls back to the first one. Set it again once they are in (and whenever they change); the `options`
    // form marks its own option `selected`, so it never needed this.
    // Only to a value that is one of the options: assigning one that is not (a microphone that is unplugged) would
    // leave the control blank, where the browser shows the first option.
    const syncValue = () => {
        if (el.value !== local.value && Array.from(el.options).some((o) => o.value === local.value)) el.value = local.value;
    };
    createEffect(syncValue);
    onMount(() => {
        const observer = new MutationObserver(syncValue);
        observer.observe(el, { childList: true, subtree: true });
        onCleanup(() => observer.disconnect());
    });
    return (
        <select
            {...rest}
            ref={el}
            id={field.id()}
            class={clsx("ui-input", densityClass(local.density), local.class)}
            aria-label={local.ariaLabel ?? rest["aria-label"]}
            aria-describedby={field.describedBy()}
            aria-invalid={field.invalid()}
            value={local.value}
            onChange={(e) => local.onChange(e.currentTarget.value)}
        >
            <Show when={local.options} fallback={local.children}>
                {(options) => (
                    // By position: callers build the array again whenever what it is made of changes, and the
                    // choices are written into the options that are there, not built again.
                    <Index each={options()}>
                        {(option) => (
                            <option value={option().value} disabled={option().disabled} selected={option().value === local.value}>
                                {option().label}
                            </option>
                        )}
                    </Index>
                )}
            </Show>
        </select>
    );
}

// ── Switch ────────────────────────────────────────────────────────────────────

export interface SwitchProps {
    checked: boolean;
    onChange: (checked: boolean) => void;
    density?: UiDensity;
    disabled?: boolean;
    id?: string;
    /** Needed unless the switch sits in a `Field`, whose label names it. */
    ariaLabel?: string;
    class?: string;
}

/** An on/off switch drawn as an outline: on is an accent line and thumb, never a solid track. */
export function Switch(props: SwitchProps): JSX.Element {
    const field = fieldAttrs(() => props.id);
    return (
        <button
            type="button"
            role="switch"
            id={field.id()}
            class={clsx("ui-switch", densityClass(props.density), props.class)}
            aria-checked={props.checked ? "true" : "false"}
            aria-label={props.ariaLabel}
            aria-describedby={field.describedBy()}
            disabled={props.disabled}
            onClick={() => props.onChange(!props.checked)}
        >
            <span class="ui-switch-thumb" />
        </button>
    );
}
