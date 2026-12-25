// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// An entry's details panel: everything that is not on the row, in a panel that opens the moment the pointer is on the row's label or its
// Details button, or the button takes keyboard focus, and is pinned by a click or Enter
// (docs/specs/SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05.md §4.2).
// WCAG 1.4.13: it stays while the pointer is over the trigger or the panel, goes about 100 ms after the pointer has left both, and
// Esc always closes it. It holds buttons, so it is a non-modal dialog, not a tooltip (APG). Only one is open at a time; a tooltip
// (tooltip-timing.ts) doesn't close one that is pinned or has the focus or the pointer in it. It never shows a value.

import { createContext, createEffect, createSignal, createUniqueId, onCleanup, Show, useContext, type JSX } from "solid-js";

import { hoverPanelMayOpen } from "@/app/drag/drag-session";
import { AnchoredPopover } from "@/app/element/anchored-popover";
import { paneScroller, passWheelToPane } from "./vault-wheel";
import { claimOpen, forgetOpen, HIDE_DELAY_MS, releaseOpen, type OpenTip } from "@/app/element/tooltip-timing";
import { IconButton } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { focusOnOpen } from "@/util/focusutil";
import { isPrimaryButtonDown } from "@/app/util/pointer-drag-state";

/** A list sliding under a still pointer does not open a panel per row: none opens this soon after a scroll (a guess, measured on a real pane). */
export const SCROLL_QUIET_MS = 120;
let lastScrollAt = Number.NEGATIVE_INFINITY;
let watching = false;

function watchScroll(): void {
    if (watching || typeof document === "undefined") return;
    watching = true;
    document.addEventListener("scroll", () => (lastScrollAt = performance.now()), { capture: true, passive: true });
}

/** For tests: forget the last scroll. */
export function resetScrollGuard(): void {
    lastScrollAt = Number.NEGATIVE_INFINITY;
}

/** The entry whose panel is pinned in one pane. Held above the rows: a refresh of the list makes new rows, and a pinned panel stays with its entry. */
function createPin() {
    const [id, set] = createSignal<string | null>(null);
    return { id, set };
}

// Rows drawn outside a pane share this one.
const loosePin = createPin();
const PanePin = createContext(loosePin);

/** A pane's own pinned panel: two panes list the same entries, and a pin in one opens nothing in the other. */
export function OwnDetailsPin(props: { children: JSX.Element }): JSX.Element {
    const pin = createPin();
    return <PanePin.Provider value={pin}>{props.children}</PanePin.Provider>;
}

/** For tests: nothing pinned outside a pane. */
export function resetPinnedCard(): void {
    loosePin.set(null);
}

/** The row's card whose panel is showing: another row's takes its place, focus in it or not, and so does the same entry's in another pane. A tooltip does not. */
let showing: ShownCard | null = null;

/** A row is its entry in its pane (`pin` is the pane's): a refresh remakes the row, which is still the same one. */
type ShownCard = { entryId: string; pin: ReturnType<typeof createPin>; close: () => void };

/** Focus goes through the link focus claim (focusOnOpen), as any field a person's own action opens. */
const focusFirst = (el: HTMLElement): void => {
    const first = el.querySelector<HTMLElement>("button, [href], input, select, textarea");
    if (first) focusOnOpen(first);
};

/** Where focus goes in and out of one row's panel: a pin takes it in, Esc gives it back to the button. */
function createPanelFocus() {
    const [trigger, setTrigger] = createSignal<HTMLElement>();
    let panel: HTMLElement | undefined;
    // A press of the button takes focus into the panel; a refresh that makes the row anew does not.
    let focusIn = false;
    return {
        trigger,
        setTrigger,
        /** Whether focus is in the panel now: read before the panel goes, for the panel's removal takes focus with it. */
        inside: () => !!panel?.isConnected && panel.contains(document.activeElement),
        giveBack: () => {
            const back = trigger();
            if (back) focusOnOpen(back);
        },
        /** A pin asked for focus: a panel on screen takes it now, one not yet mounted takes it when it is. */
        pin: (on: boolean) => {
            if (on && panel?.isConnected) focusFirst(panel);
            else focusIn = on;
        },
        /** No pin is waiting for a panel. */
        forgetPin: () => (focusIn = false),
        setPanel: (el: HTMLElement) => {
            panel = el;
            if (!focusIn) return;
            focusIn = false;
            requestAnimationFrame(() => focusFirst(el));
        },
    };
}

/** While the panel is open it takes the place of another row's, and holds the one open slot tooltips share. */
function holdPlaceWhileOpen(open: () => boolean, card: ShownCard, handle: OpenTip, shut: () => void): void {
    const leave = () => {
        if (showing === card) showing = null;
    };
    createEffect(() => {
        if (open()) {
            if (showing && (showing.entryId !== card.entryId || showing.pin !== card.pin)) showing.close();
            showing = card;
            claimOpen(handle);
        } else {
            leave();
            releaseOpen(handle);
            shut();
        }
    });
    onCleanup(() => {
        leave();
        forgetOpen(handle);
    });
}

/** What one row's card is doing: open from the pointer, from keyboard focus, or pinned. */
export function createDetailsCard(entryId: string) {
    watchScroll();
    const [hover, setHover] = createSignal(false);
    const [focused, setFocused] = createSignal(false);
    const pin = useContext(PanePin);
    const pinned = () => pin.id() === entryId;
    const setPinned = (on: boolean) => pin.set((was) => (on ? entryId : was === entryId ? null : was));
    // Esc closed it while the pointer or focus was still there: it stays shut until both have left.
    const [dismissed, setDismissed] = createSignal(false);
    let hideTimer: ReturnType<typeof setTimeout> | undefined;
    let pointerInPanel = false;
    const focus = createPanelFocus();

    const open = () => pinned() || ((hover() || focused()) && !dismissed());
    const shut = () => {
        setPinned(false);
        setHover(false);
        setFocused(false);
    };
    const card = { entryId, pin, close: shut };
    const handle: OpenTip = {
        close: () => {
            // A tooltip claims the one open slot, on a control inside the panel (a Stop button, a Check button) or anywhere
            // else. That never closes a pinned panel, nor one under the pointer or the focus that is using it.
            if (pinned() || pointerInPanel || focus.inside()) return;
            shut();
        },
    };
    holdPlaceWhileOpen(open, card, handle, () => {
        // A pin that was asked for but never mounted a panel must not move focus into a later one.
        focus.forgetPin();
        // However the panel went, the pointer is not on it: no leave event says so once it is gone.
        pointerInPanel = false;
    });
    onCleanup(() => clearTimeout(hideTimer));

    const enter = () => {
        clearTimeout(hideTimer);
        if (isPrimaryButtonDown() || !hoverPanelMayOpen() || performance.now() - lastScrollAt < SCROLL_QUIET_MS) return;
        setHover(true);
    };
    const leave = () => {
        clearTimeout(hideTimer);
        hideTimer = setTimeout(() => {
            setHover(false);
            if (!focused()) setDismissed(false);
        }, HIDE_DELAY_MS);
    };
    return {
        open,
        pinned,
        /** For the label block and the button: the pointer, and keyboard focus on the button. */
        zone: {
            onPointerEnter: enter,
            onPointerMove: () => !hover() && enter(),
            onPointerLeave: leave,
            onFocusIn: (e: FocusEvent) => {
                if ((e.target as HTMLElement).matches?.(":focus-visible")) setFocused(true);
            },
            onFocusOut: () => {
                setFocused(false);
                if (!hover()) setDismissed(false);
            },
        },
        /** The panel keeps the card open while the pointer is on it. */
        onPanelEnter: () => {
            pointerInPanel = true;
            clearTimeout(hideTimer);
        },
        onPanelLeave: () => {
            pointerInPanel = false;
            // A tooltip on a control inside took the open slot: it is gone with the pointer, and the panel holds the slot again.
            if (open()) claimOpen(handle);
            leave();
        },
        togglePin: () => {
            setDismissed(false);
            const on = !pinned();
            setPinned(on);
            focus.pin(on);
        },
        dismiss: (reason: "outside" | "escape") => {
            const stillThere = hover() || focused();
            // Esc takes focus back to the button when it was in the panel, which the panel's removal would otherwise lose.
            const hadFocus = reason === "escape" && focus.inside();
            setPinned(false);
            setHover(false);
            setFocused(false);
            pointerInPanel = false;
            if (reason === "escape" && (stillThere || hadFocus)) setDismissed(true);
            if (hadFocus) focus.giveBack();
        },
        setTrigger: focus.setTrigger,
        setPanel: focus.setPanel,
        trigger: focus.trigger,
    };
}

export type DetailsCard = ReturnType<typeof createDetailsCard>;

/** The Details button of a row: its keyboard stop, and the click that pins the panel. */
export function DetailsButton(props: { label: string; card: DetailsCard; panelId: string }): JSX.Element {
    return (
        <IconButton
            ref={(el: HTMLElement) => props.card.setTrigger(el)}
            icon="circle-info"
            label={t("vault.details.open", { label: props.label })}
            tooltip={false}
            density="compact"
            aria-expanded={props.card.open()}
            aria-haspopup="dialog"
            aria-controls={props.card.open() ? props.panelId : undefined}
            onClick={() => props.card.togglePin()}
            {...props.card.zone}
        />
    );
}

/** The panel, while the card is open. `children` is what it holds. */
export function DetailsPanel(props: { label: string; card: DetailsCard; panelId: string; containWithin?: () => HTMLElement | null | undefined; children: JSX.Element }): JSX.Element {
    return (
        <Show when={props.card.open() && props.card.trigger()}>
            {(anchor) => (
                <AnchoredPopover
                    anchor={anchor()}
                    placement="bottom-end"
                    gutter={4}
                    containWithin={props.containWithin}
                    alignToAnchorSide
                    flipAbove
                    fitHeight
                    fitWidth
                    operatorOnly
                    onDismiss={props.card.dismiss}
                    role="dialog"
                    aria-label={t("vault.details.title", { label: props.label })}
                    class="vault-details-panel"
                    ref={(el) => {
                        el.id = props.panelId;
                        props.card.setPanel(el);
                        // The wheel over the panel scrolls the pane behind it (a panel too tall for its room scrolls itself first).
                        el.addEventListener("wheel", (e) => passWheelToPane(e, paneScroller(anchor()), el), { passive: false });
                        el.addEventListener("pointerenter", props.card.onPanelEnter);
                        el.addEventListener("pointerleave", props.card.onPanelLeave);
                    }}
                >
                    {props.children}
                </AnchoredPopover>
            )}
        </Show>
    );
}

/** An id for a row's panel. */
export const newPanelId = (): string => `vault-details-${createUniqueId()}`;
