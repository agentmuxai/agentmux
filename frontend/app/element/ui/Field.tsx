// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Tooltip } from "@/app/element/tooltip";
import clsx from "clsx";
import {
    createContext,
    createEffect,
    createSignal,
    createUniqueId,
    type JSX,
    onCleanup,
    onMount,
    Show,
    useContext,
} from "solid-js";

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

/**
 * Whether the last thing the person did was press Tab. A control that takes focus on its own (a dialog's first box) or
 * from a click does not hold its explanation open: it opens on hover, or when Tab arrives at it.
 */
let arrivedByTab = false;
let watchingModality = false;
function watchModality(): void {
    if (watchingModality || typeof document === "undefined") return;
    watchingModality = true;
    document.addEventListener("keydown", (e) => (arrivedByTab = e.key === "Tab"), true);
    document.addEventListener("pointerdown", () => (arrivedByTab = false), true);
}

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
     * instant hover (on the row, while a control in it has focus, and by tapping the small info mark): see
     * `.claude/skills/ui-form-fields`.
     */
    layout?: "inline" | "stacked" | "compact";
    /**
     * Where the small mark that opens the explanation sits in `compact`: `end` (the default) after the control, or
     * `heading` right after a visible heading, so a row reads heading, mark, control. Settings rows use `heading`: it
     * is what keeps a boolean row one line. A ghosted heading has no visible label to follow, so the mark stays last.
     */
    info?: "end" | "heading";
    /** Id for the control. Generated when omitted. */
    id?: string;
    class?: string;
    children: JSX.Element;
}

/** What the two layouts share: the Field's props, the ids it hands out, and the context its controls read. */
interface FieldParts {
    field: FieldProps;
    id: () => string;
    labelId: string;
    descriptionId: string;
    hintId: string;
    errorId: string;
    context: FieldContextValue;
}

/** The note under a control (hint) and the error in the error colour: the same in every layout. */
function FieldNotes(props: { parts: FieldParts }): JSX.Element {
    const { hintId, errorId } = props.parts; // fixed for the Field's life
    return (
        <>
            <Show when={props.parts.field.hint != null}>
                <div class="ui-field-hint" id={hintId}>
                    {props.parts.field.hint}
                </div>
            </Show>
            <Show when={props.parts.field.error}>
                <div class="ui-field-error" id={errorId}>
                    {props.parts.field.error}
                </div>
            </Show>
        </>
    );
}

/** The `inline` and `stacked` layouts: label and description on one side, the control and its notes on the other. */
function LabelledRow(props: { parts: FieldParts }): JSX.Element {
    const { labelId, descriptionId } = props.parts; // fixed for the Field's life
    const field = () => props.parts.field;
    return (
        <div class={clsx("ui-field", `ui-field--${field().layout ?? "inline"}`, field().class)}>
            <div class="ui-field-text">
                <Show
                    when={field().adornment != null}
                    fallback={
                        <label class="ui-field-label" id={labelId} for={props.parts.id()}>
                            {field().label}
                        </label>
                    }
                >
                    <div class="ui-field-label-row">
                        <label class="ui-field-label" id={labelId} for={props.parts.id()}>
                            {field().label}
                        </label>
                        {field().adornment}
                    </div>
                </Show>
                <Show when={field().description != null}>
                    <div class="ui-field-description" id={descriptionId}>
                        {field().description}
                    </div>
                </Show>
            </div>
            <div class="ui-field-control">
                <FieldContext.Provider value={props.parts.context}>{field().children}</FieldContext.Provider>
                <FieldNotes parts={props.parts} />
            </div>
        </div>
    );
}

/** The small "i" for a finger: a tap pins the hover open, a second tap closes it. */
function InfoMark(props: { onToggle: () => void }): JSX.Element {
    // Not a tab stop and hidden from a screen reader, which has the description through aria-describedby. A press must
    // not move focus onto the mark: the row would count that as keyboard focus and keep the explanation open after the
    // second tap un-pins it.
    return (
        <button
            type="button"
            class="ui-field-info"
            tabindex="-1"
            aria-hidden="true"
            onMouseDown={(e) => e.preventDefault()}
            onClick={props.onToggle}
        >
            {/* The glyph is drawn by `.ui-field-info::before`, so the mark adds nothing to the label's text. */}
        </button>
    );
}

/**
 * The explanation for a screen reader (`aria-describedby`), hidden from the eye. A link in it (a place link in a Settings
 * description) would still be a tab stop, with no visible focus; the visible copy in the hover has the working links.
 */
function HiddenDescription(props: { id: string; children: JSX.Element }): JSX.Element {
    let el: HTMLDivElement | undefined;
    const untab = () =>
        el
            ?.querySelectorAll("a, button, input, select, textarea, [tabindex]")
            .forEach((n) => n.setAttribute("tabindex", "-1"));
    onMount(() => {
        untab();
        // A description that changes while the Field lives brings new links.
        const watch = new MutationObserver(untab);
        watch.observe(el!, { childList: true, subtree: true });
        onCleanup(() => watch.disconnect());
    });
    return (
        <div ref={el} class="ui-field-description ui-field-description--sr" id={props.id}>
            {props.children}
        </div>
    );
}

/**
 * A text label split into everything before its last word and that word, so the mark can travel with the last word
 * (see CompactRowContent). A label that is not text cannot be split.
 */
function splitLastWord(label: JSX.Element): { head: string; tail: string } | null {
    if (typeof label !== "string") return null;
    const m = /\S+$/.exec(label);
    if (!m) return null;
    return { head: label.slice(0, m.index), tail: m[0] };
}

/**
 * The compact row's content: the heading (the label, any adornment, and — when the Field asks for it — the mark that
 * opens the explanation), the control, and the mark alone at the row's end when it does not follow the heading.
 */
function CompactRowContent(p: { parts: FieldParts; ghosted: () => boolean; onToggle: () => void }): JSX.Element {
    const field = () => p.parts.field;
    const { labelId } = p.parts; // fixed for the Field's life
    // The mark follows a visible heading when the Field asks (`info="heading"`, Settings rows): the heading and the mark
    // are then one item, so a long heading wraps its text instead of pushing the mark (and the control) onto lines of
    // their own. A ghosted heading is only the control's hidden name, so the mark stays at the row's end.
    const inHeading = () => field().info === "heading" && !p.ghosted();
    // With a text label the mark joins the label's last word, so a last word that fills the line takes the mark down
    // with it instead of leaving the mark alone on the next line (the look check, 2026-12-08).
    const tail = () => (inHeading() && field().description != null ? splitLastWord(field().label) : null);
    return (
        <div class="ui-field-compact-row">
            <div class={clsx("ui-field-heading", p.ghosted() && "ui-field-heading--ghosted")}>
                {/* The label names the control either way: visible beside a control that can't show ghost text,
                    hidden (still its accessible name) when the heading is the ghost text. */}
                <label
                    class={clsx("ui-field-label", p.ghosted() && "ui-field-label--sr")}
                    id={labelId}
                    for={p.parts.id()}
                >
                    <Show when={tail()} fallback={field().label}>
                        {(t) => (
                            <>
                                {t().head}
                                <span class="ui-field-label-tail">
                                    {t().tail}
                                    <InfoMark onToggle={p.onToggle} />
                                </span>
                            </>
                        )}
                    </Show>
                </label>
                {field().adornment}
                <Show when={field().description != null && inHeading() && tail() == null}>
                    <InfoMark onToggle={p.onToggle} />
                </Show>
            </div>
            <div class="ui-field-control">
                <FieldContext.Provider value={p.parts.context}>{field().children}</FieldContext.Provider>
            </div>
            <Show when={field().description != null && !inHeading()}>
                <InfoMark onToggle={p.onToggle} />
            </Show>
        </div>
    );
}

/**
 * The `compact` layout. The explanation (and, once the ghost text is gone, the heading) shows in a hover with no delay,
 * on the row, while a control inside it has focus, and while the info mark is pinned open by a tap.
 */
function CompactRow(props: { parts: FieldParts; ghosted: () => boolean }): JSX.Element {
    const { descriptionId } = props.parts; // fixed for the Field's life
    const field = () => props.parts.field;
    watchModality();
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
    // The explanation renders in a portal, outside the row: a press or focus on a link inside it is not leaving the field.
    // Only this field's own panel: another field's open panel is somewhere else to be.
    let tip: HTMLDivElement | undefined;
    const inside = (n: EventTarget | null) =>
        n instanceof Element
            ? !!(root?.contains(n) || (tip && n.closest(".ui-field-tip") === tip))
            : n instanceof Node && !!root?.contains(n);
    // A pinned explanation closes on a press outside the row (the mark takes no focus, so there is no blur to close it), on Escape and on Tab.
    createEffect(() => {
        if (!pinned()) return;
        const outside = (e: Event) => {
            if (!inside(e.target)) setPinned(false);
        };
        const escape = (e: KeyboardEvent) => (e.key === "Escape" || e.key === "Tab") && setPinned(false);
        document.addEventListener("pointerdown", outside, true);
        document.addEventListener("keydown", escape, true);
        onCleanup(() => {
            document.removeEventListener("pointerdown", outside, true);
            document.removeEventListener("keydown", escape, true);
        });
    });
    const heading = () => props.ghosted() && filled();
    const hasTip = () => field().description != null || heading();

    return (
        <div
            ref={root}
            class={clsx("ui-field", "ui-field--compact", props.ghosted() && "ui-field--ghosted", field().class)}
            onFocusIn={() => {
                refreshFilled();
                if (arrivedByTab) setFocused(true);
            }}
            onFocusOut={(e) => {
                if (inside(e.relatedTarget)) return;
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
                    <div ref={tip} class="ui-field-tip">
                        <Show when={heading()}>
                            <div class="ui-field-tip-title">{field().label}</div>
                        </Show>
                        <Show when={field().description != null}>
                            <div class="ui-field-tip-text">{field().description}</div>
                        </Show>
                    </div>
                }
            >
                <CompactRowContent parts={props.parts} ghosted={props.ghosted} onToggle={() => setPinned((v) => !v)} />
            </Tooltip>
            <Show when={field().description != null}>
                <HiddenDescription id={descriptionId}>{field().description}</HiddenDescription>
            </Show>
            <FieldNotes parts={props.parts} />
        </div>
    );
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
    const parts: FieldParts = { field: props, id, labelId, descriptionId, hintId, errorId, context };

    return (
        <Show when={compact()} fallback={<LabelledRow parts={parts} />}>
            <CompactRow parts={parts} ghosted={ghosted} />
        </Show>
    );
}
