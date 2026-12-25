// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * PaneRow — the shared "auxiliary pin" row primitive for the agent pane.
 *
 * One uniform, status-accented row: sigil + title + meta + tail + actions,
 * with an optional inline-expanded body slot. It is the chrome the pinned
 * ActivityDock rows use and the forthcoming fork bar will reuse, so every
 * pin-shaped surface shares one look, one set of status accents, and one
 * interaction model instead of bespoke per-surface markup.
 *
 * Presentational only — it owns no data and derives nothing. Callers pass a
 * fully-resolved row (the "derive pins from a source of truth" rule lives in
 * the caller). Spec: docs/specs/SPEC_AGENT_PANE_FORKS_AND_AUX_PINS_2026_06_15.md §5.2.
 */

import clsx from "clsx";
import { Button } from "@/app/element/ui/Button";
import { CloseButton } from "@/app/element/ui/CloseButton";
import { tip } from "@/app/element/tip";
import { For, Show, type JSX } from "solid-js";
import { makeIconClass } from "@/util/util";
import "./PaneRow.scss";

/** Status accent — drives the 3px left-border colour (and dim for terminal). */
type PaneRowAccent =
    | "running"
    | "active"
    | "idle"
    | "done"
    | "error"
    | "stopped"
    | "neutral";

export interface PaneRowAction {
    /** Single-glyph button label (e.g. "■" stop, "⌫" close).
     *  Ignored when `icon` is set. */
    glyph?: string;
    /** FontAwesome icon key (e.g. "vault") — takes precedence over `glyph`
     *  when set, for actions that need to visually match an icon used
     *  elsewhere (e.g. the widget bar) rather than an emoji approximation. */
    icon?: string;
    /** Optional text rendered after the glyph (e.g. "Retry now", "Login Again").
     *  Turns the icon button into a labelled button for action-heavy rows like
     *  the failure-recovery row. */
    label?: string;
    /** Accessible name / tooltip. */
    title: string;
    /** Receives the click event — most actions ignore it; actions that need
     *  to anchor a popover (e.g. a context-menu picker) at the click
     *  position use it. Optional (not just optionally-ignored) so existing
     *  callers that invoke `onClick()` directly — every current test in
     *  `failure-accessory.test.ts` does — keep typechecking without a
     *  synthetic event; the real render call site always passes one. */
    onClick: (e?: MouseEvent) => void;
    /** A dismiss: the kit's CloseButton (a ✕ that turns red on hover), named by `title`. */
    close?: boolean;
    /** Draws the button in the danger tone (destructive actions). */
    danger?: boolean;
    /** Emphasise as the primary action (filled accent). */
    primary?: boolean;
    /** Disable the button (e.g. a Retry mid-flight). */
    disabled?: boolean;
    /** The button speaks for the person (it sends a person-only command): it marks itself `data-operator-only`, which agents' UI click and key presses refuse. */
    operatorOnly?: boolean;
}

interface PaneRowProps {
    sigil: string;
    title: string;
    /** Compact right-of-title metadata (elapsed, token totals, branch label…). */
    meta?: string;
    /** Latest line / last message — ellipsised, monospace. */
    tail?: string;
    /** Status accent; defaults to "neutral". */
    accent?: PaneRowAccent;
    actions?: PaneRowAction[];
    /** The row is a prompt addressed to the person (a veto, an approval): it marks itself
     *  `data-operator-only`, which agents' UI query, click and key presses leave out and refuse
     *  (crates/cef/src/browser_api/scripts/query.js). */
    operatorOnly?: boolean;
    /** The title wraps to as many lines as it needs instead of ending in an ellipsis. A row with labelled actions always does. */
    wrap?: boolean;
    /** Applies the expanded modifier and reveals the body slot. */
    expanded?: boolean;
    /** Clicking the summary (e.g. toggle-expand or switch-to). */
    onActivate?: () => void;
    /** Inline-expanded content (live log, preview…), shown when `expanded`. */
    children?: JSX.Element;
}

export const PaneRow = (props: PaneRowProps): JSX.Element => {
    return (
        <div
            data-operator-only={props.operatorOnly ? "" : undefined}
            class={clsx("pane-row", `pane-row--${props.accent ?? "neutral"}`, {
                "pane-row--expanded": props.expanded,
                // Text-button rows (the failure-recovery row) wrap/stack on
                // narrow panes; icon-only pin rows keep their single line.
                "pane-row--labeled-actions": props.actions?.some((a) => a.label),
                "pane-row--wrap": props.wrap,
            })}
        >
            <div
                class="pane-row-summary"
                onClick={() => props.onActivate?.()}
            >
                {/* One item of the row, so a title that takes a line of its own keeps its sigil beside it. */}
                <span class="pane-row-lead">
                    <span class="pane-row-sigil" aria-hidden="true">{props.sigil}</span>
                    <span class="pane-row-title">{props.title}</span>
                </span>
                <Show when={props.meta}>
                    <span class="pane-row-meta">{props.meta}</span>
                </Show>
                <Show when={props.tail}>
                    {/* U+2192 (→), not U+21B3 (↳) — see
                        SPEC_ACTIVITY_DOCK_TITLE_WIDTH_AND_TAIL_GLYPH_2026_09_05.md §3.1. */}
                    <span class="pane-row-tail">→ {props.tail}</span>
                </Show>
                <For each={props.actions ?? []}>
                    {(action) => (
                        <Show
                            when={!action.close}
                            fallback={
                                <CloseButton
                                    size="sm"
                                    class="pane-row-action"
                                    label={action.title}
                                    tooltip={false}
                                    {...tip(action.title)}
                                    disabled={action.disabled}
                                    // stopPropagation so an action never also fires onActivate.
                                    onClick={(e) => { e.stopPropagation(); action.onClick(e); }}
                                />
                            }
                        >
                        <Button
                            density="compact"
                            tone={action.danger || action.primary ? "danger" : "neutral"}
                            class={clsx("pane-row-action", action.label && "pane-row-action--labeled")}
                            title={action.title}
                            aria-label={action.title}
                            disabled={action.disabled}
                            data-operator-only={action.operatorOnly ? "" : undefined}
                            // stopPropagation so an action never also fires onActivate.
                            onClick={(e) => { e.stopPropagation(); action.onClick(e); }}
                        >
                            <Show
                                when={action.icon}
                                fallback={<span aria-hidden="true">{action.glyph}</span>}
                            >
                                {(icon) => <i class={makeIconClass(icon(), true)} aria-hidden="true" />}
                            </Show>
                            <Show when={action.label}>
                                <span class="pane-row-action-text">{action.label}</span>
                            </Show>
                        </Button>
                        </Show>
                    )}
                </For>
            </div>

            <Show when={props.expanded && props.children}>
                <div class="pane-row-body" onClick={(e) => e.stopPropagation()}>
                    {props.children}
                </div>
            </Show>
        </div>
    );
};

PaneRow.displayName = "PaneRow";
