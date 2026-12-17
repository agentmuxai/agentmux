// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentSearchBar — in-session search overlay for agent panes.
 *
 * Appears in the pane's top band (top-band/) when Ctrl+F is pressed, as its `controls` item
 * (AgentFindBandItem.tsx registers it).
 * Performs case-insensitive substring search over the currently-loaded document
 * nodes (the in-memory slice, not the full persisted history — searching the
 * full history would require a backend blockfile:search RPC, which is out of
 * scope for this PR).
 *
 * Keyboard handling:
 *   Enter        → next match
 *   Shift+Enter  → previous match
 *   Escape       → close
 * The dim switch sits between the step buttons and close, the focus order of SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE §4.6.
 * F3 and Shift+F3 step too: the pane's keyboard hook handles them (hooks/useAgentKeyboard.ts), with the field
 * focused or not. The count is announced through a polite live region that changes at most every
 * LIVE_COUNT_MS, so typing does not read out every count (SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE_2026_11_06 §4.6).
 */

import { t } from "@/app/i18n/i18n";
import { createEffect, createSignal, on, onCleanup, Show, untrack, type Accessor, type JSX } from "solid-js";
import { CloseButton, IconButton, TextInput } from "@/app/element/ui";
import { keyLabel } from "@/app/keybindings";

/** The announced count changes at most this often. */
export const LIVE_COUNT_MS = 400;

/** A value that follows `source` at once the first time and at most once per `ms` after, ending on the latest. */
function createThrottled<T>(source: Accessor<T>, ms: number): Accessor<T> {
    const [value, setValue] = createSignal<T>(untrack(source));
    let last = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    createEffect(
        on(
            source,
            (next) => {
                clearTimeout(timer);
                const wait = ms - (Date.now() - last);
                const apply = () => {
                    last = Date.now();
                    setValue(() => next);
                };
                if (wait <= 0) apply();
                else timer = setTimeout(apply, wait);
            },
            { defer: true }
        )
    );
    onCleanup(() => clearTimeout(timer));
    return value;
}

export interface AgentSearchBarProps {
    visible: Accessor<boolean>;
    onSearch: (query: string) => void;
    onNext: () => void;
    onPrev: () => void;
    onClose: () => void;
    /** 0-based index of the current match. -1 if no matches. */
    matchIndex: Accessor<number>;
    matchCount: Accessor<number>;
    /** A pass is taking long enough to say so. */
    searching?: Accessor<boolean>;
    /** The current match is in a row that cannot show it: the count says so, rather than leave the jump on nothing. */
    unseen?: Accessor<boolean>;
    /** What is typed, as typed: a bar brought back after a recycle, or drawn again, starts with it and leaves the caret alone. */
    text?: Accessor<string | undefined>;
    /** Dim mode: rows that do not match are shown at reduced strength while a query is showing. */
    dim?: Accessor<boolean>;
    onDimChange?: (dim: boolean) => void;
    /** Drawn only so the band can measure it, out of sight: no focus, no live region, the field at its narrowest. */
    measuring?: boolean;
}

export const AgentSearchBar = (props: AgentSearchBarProps): JSX.Element => {
    const handleKeyDown = (e: KeyboardEvent) => {
        if (e.key === "Escape") {
            e.preventDefault();
            props.onClose();
        } else if (e.key === "Enter") {
            e.preventDefault();
            if (e.shiftKey) props.onPrev();
            else props.onNext();
        }
    };

    const counterText = () => {
        if (props.searching?.()) return "Searching…";
        const count = props.matchCount();
        if (count === 0) return "No matches";
        // Matches were found while none is current (rows arrived after a search that had none): count them.
        if (props.matchIndex() < 0) return count === 1 ? "1 match" : `${count} matches`;
        const place = `${props.matchIndex() + 1} of ${count}`;
        return props.unseen?.() ? `${place} · ${t("agentSearchBar.unseen")}` : place;
    };

    const announced = createThrottled(counterText, LIVE_COUNT_MS);

    return (
        <Show when={props.visible()}>
            <div
                class="agent-search-bar"
                classList={{ "agent-search-bar--measuring": props.measuring }}
                role={props.measuring ? undefined : "search"}
                aria-label={props.measuring ? undefined : t("agentSearchBar.find")}
            >
                <TextInput
                    variant="plain"
                    ref={(el) => {
                        if (props.measuring) return;
                        // A bar with text, even empty text (brought back after a recycle, or drawn again), shows it and
                        // leaves the caret where the person had it; only a bar nobody has typed in takes it.
                        const typed = props.text?.();
                        if (typed !== undefined) {
                            el.value = typed;
                            return;
                        }
                        // Auto-focus when the bar appears. The setTimeout defers
                        // the focus call past the current render frame so the
                        // element is guaranteed to be mounted and visible.
                        setTimeout(() => el?.focus(), 0);
                    }}
                    class="agent-search-input"
                    type="text"
                    placeholder={t("agentSearchBar.placeholder")}
                    aria-label={t("agentSearchBar.find")}
                    onInput={(e) => {
                        props.onSearch(e.currentTarget.value);
                    }}
                    onKeyDown={handleKeyDown}
                />
                <span class="agent-search-counter" aria-hidden="true">
                    {counterText()}
                </span>
                <Show when={!props.measuring}>
                    <span class="sr-only agent-search-live" role="status" aria-live="polite">
                        {announced()}
                    </span>
                </Show>
                <div class="agent-search-actions">
                    <IconButton icon="caret-up" label={t("agentSearchBar.prev", { primary: keyLabel("shift+Enter"), secondary: keyLabel("shift+F3") })} density="compact" onClick={() => props.onPrev()} />
                    <IconButton icon="caret-down" label={t("agentSearchBar.next", { primary: keyLabel("Enter"), secondary: keyLabel("F3") })} density="compact" onClick={() => props.onNext()} />
                    <Show when={props.dim && props.onDimChange}>
                        <IconButton
                            icon="circle-half-stroke"
                            label={t("agentSearchBar.dim")}
                            density="compact"
                            pressed={props.dim!()}
                            onClick={() => props.onDimChange!(!props.dim!())}
                        />
                    </Show>
                    <CloseButton size="sm" label={t("agentSearchBar.close", { key: keyLabel("Escape") })} onClick={() => props.onClose()} />
                </div>
            </div>
        </Show>
    );
};

AgentSearchBar.displayName = "AgentSearchBar";
