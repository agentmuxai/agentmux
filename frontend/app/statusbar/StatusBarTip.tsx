// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Replaces the status bar's pure-CSS `[data-tip]:hover::after` tooltip
 * with a real, Portal'd DOM element that participates in the airspace-clip
 * mechanism. A CSS `::after` pseudo-element is never a real DOM node —
 * it can't be tagged `data-pane-overlay`, measured by a `ResizeObserver`,
 * or registered with `usePaneOverlay()`, so it could never paint over a
 * native browser-pane HWND (the same "airspace problem" the status-bar
 * popovers had — SPEC_PANE_OVERLAY_AUTO_CLIP_2026_05_11.md,
 * SPEC_STATUS_BAR_POPOVER_AIRSPACE_CLIP_2026_08_17.md).
 *
 * Keeps the exact call-site API unchanged: any status-bar descendant with
 * a `data-tip="…"` attribute still gets a hover/focus-visible balloon,
 * with zero JSX changes needed at any of the existing call sites. A single
 * delegated `mouseover`/`mouseout`/`focusin`/`focusout` listener on
 * `document` (mirrors the existing delegated outside-click-to-close
 * listeners already used throughout this directory) replaces the
 * per-element `:hover`/`:focus-visible` CSS selectors — this mirrors how
 * `pane-overlay-auto.ts` made the `data-pane-overlay` clip itself
 * declarative instead of requiring a hook at every call site.
 *
 * Mount exactly once (in `StatusBar.tsx`).
 */

import { hoverPanelMayOpen, onHoverPanelsBlocked } from "@/app/drag/drag-session";
import { AnchoredPopover } from "@/app/element/anchored-popover";
import { splitTip } from "@/app/element/tip-text";
import { isMenuAtOpen, tipHeldByMenu } from "@/app/util/menu-at-open";
import { createEffect, createSignal, on, onCleanup, Show, type JSX } from "solid-js";
import "./StatusBarTip.scss";

/** How often a showing tip checks that its item is still on the page and still says the same. */
const ANCHOR_CHECK_MS = 250;

interface TipBalloonProps {
    target: HTMLElement;
    text: string;
}

/**
 * The balloon itself, split out so AnchoredPopover's positioning and airspace
 * cut run for ITS OWN mount lifecycle (only while a tip is showing). A cursor
 * sweeping the status bar mounts and disposes a balloon per `[data-tip]` it
 * crosses, often inside one frame; AnchoredPopover cancels a frame that has
 * not run yet, so no `autoUpdate` outlives its balloon (a leak seen live
 * 2026-09-22: 4,718 throws in one hour).
 */
const TipBalloon = (props: TipBalloonProps): JSX.Element => (
    <AnchoredPopover
        anchor={props.target}
        placement="top"
        overlayKeys={false}
        class="status-bar-tip-balloon tip-panel"
        shellClass="status-bar-tip-shell"
    >
        <Show when={splitTip(props.text)} fallback={props.text}>
            {(parts) => (
                <>
                    <div class="tip-title">{parts().title}</div>
                    <div class="tip-body">{parts().body}</div>
                </>
            )}
        </Show>
    </AnchoredPopover>
);

TipBalloon.displayName = "TipBalloon";

/**
 * The item under the pointer can be redrawn or removed while its tip shows, and a removed element gets no mouseout: the
 * balloon stayed, measured against an element that is no longer on the page, in the window's top-left corner. While a tip
 * shows, it goes with its item, and says what the item says now. Call inside the component.
 */
function followShowingTip(activeEl: () => HTMLElement | null, text: () => string, setText: (t: string) => void, hide: () => void): void {
    createEffect(() => {
        const el = activeEl();
        if (!el) return;
        const watch = setInterval(() => {
            const now = el.getAttribute("data-tip") ?? "";
            if (!el.isConnected || !now) return hide();
            if (now !== text()) setText(now);
        }, ANCHOR_CHECK_MS);
        onCleanup(() => clearInterval(watch));
    });
}

/**
 * Nothing else delivers a mouseout when the pointer goes out of the window (over a browser pane's own window, or to
 * another application), the window loses focus, the page is hidden or Escape is pressed. Call inside the component.
 */
function hideOnLeavingTheWindow(hide: () => void): void {
    const onKeyDown = (e: KeyboardEvent) => {
        if (e.key === "Escape") hide();
    };
    const onVisibility = () => {
        if (document.visibilityState === "hidden") hide();
    };
    window.addEventListener("blur", hide);
    document.documentElement.addEventListener("mouseleave", hide);
    document.addEventListener("keydown", onKeyDown, true);
    document.addEventListener("visibilitychange", onVisibility);
    onCleanup(() => {
        window.removeEventListener("blur", hide);
        document.documentElement.removeEventListener("mouseleave", hide);
        document.removeEventListener("keydown", onKeyDown, true);
        document.removeEventListener("visibilitychange", onVisibility);
    });
}

/**
 * It gives way to a menu (`openMenuAt`): a balloon goes, or does not come, as one is open, and its item stays without
 * one until the pointer has left it. Call inside the component.
 */
function giveWayToMenus(activeEl: () => HTMLElement | null, hide: () => void) {
    let sentAway: HTMLElement | null = null;
    const sendAway = (el: HTMLElement) => {
        sentAway = el;
        hide();
    };
    const onMenu = () => {
        const el = activeEl();
        if (el && tipHeldByMenu(el)) sendAway(el);
    };
    createEffect(on(isMenuAtOpen, onMenu, { defer: true }));
    return {
        keeps: (el: HTMLElement): boolean => {
            if (tipHeldByMenu(el)) sendAway(el);
            return el === sentAway;
        },
        left: (el: HTMLElement) => {
            if (el === sentAway) sentAway = null;
        },
    };
}

export const StatusBarTip = (): JSX.Element => {
    const [activeEl, setActiveEl] = createSignal<HTMLElement | null>(null);
    const [text, setText] = createSignal("");
    const show = (el: HTMLElement) => {
        setText(el.getAttribute("data-tip") ?? "");
        setActiveEl(el);
    };
    const hide = () => setActiveEl(null);
    const menu = giveWayToMenus(activeEl, hide);

    const findTipEl = (t: EventTarget | null): HTMLElement | null => {
        if (!(t instanceof Element)) return null;
        const el = t.closest<HTMLElement>("[data-tip]");
        if (!el) return null;
        // Scope to the status bar itself and its own portaled popovers
        // (HostPopoverPanel/BackendStatusPanel render via <Portal> to
        // document.body, so their content is no longer a DOM descendant of
        // `.status-bar` — `.status-bar-popover` is the shared marker class
        // both carry). Elsewhere in the app (e.g. the editor file-tree
        // toolbar, editor-view.scss's own `[data-tip]:hover::after` copy)
        // keeps its separate, untouched CSS tooltip — this listener is
        // deliberately document-scoped for reach into the portaled
        // popovers, not because it should own every `data-tip` in the app.
        if (!el.closest(".status-bar, .status-bar-popover")) return null;
        return el;
    };

    const onMouseOver = (e: MouseEvent) => {
        const el = findTipEl(e.target);
        if (el && el !== activeEl() && hoverPanelMayOpen() && !menu.keeps(el)) show(el);
    };
    const onMouseOut = (e: MouseEvent) => {
        const el = findTipEl(e.target);
        if (!el) return;
        // Moving to a descendant of the same tip element isn't a real
        // "leave" — mouseout/mouseover fire on every inner boundary
        // crossing too (they bubble, unlike mouseenter/mouseleave).
        const related = e.relatedTarget;
        if (related instanceof Node && el.contains(related)) return;
        menu.left(el);
        if (el === activeEl()) hide();
    };
    // A click on the item ends its tip: the popover the click opens (the agent list, the token breakdown) opens
    // where the balloon is, and the pointer stays on the item, so no mouseout would take it away.
    const onClick = (e: MouseEvent) => {
        const el = findTipEl(e.target);
        if (el && el === activeEl()) hide();
    };
    // `:focus-visible` parity with the CSS this replaces — keyboard-tabbing
    // onto a status-bar control shows its tip too, not just hover.
    const onFocusIn = (e: FocusEvent) => {
        const el = findTipEl(e.target);
        if (el && el.matches(":focus-visible") && hoverPanelMayOpen() && !menu.keeps(el)) show(el);
    };
    const onFocusOut = (e: FocusEvent) => {
        const el = findTipEl(e.target);
        if (!el) return;
        menu.left(el);
        if (el === activeEl()) hide();
    };

    // A pane or a tab is dragged (drag-session.ts): the balloon goes now (a drag delivers no mouseout).
    onCleanup(onHoverPanelsBlocked(hide));

    followShowingTip(activeEl, text, setText, hide);
    hideOnLeavingTheWindow(hide);

    document.addEventListener("mouseover", onMouseOver);
    document.addEventListener("mouseout", onMouseOut);
    document.addEventListener("click", onClick);
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("focusout", onFocusOut);
    onCleanup(() => {
        document.removeEventListener("mouseover", onMouseOver);
        document.removeEventListener("mouseout", onMouseOut);
        document.removeEventListener("click", onClick);
        document.removeEventListener("focusin", onFocusIn);
        document.removeEventListener("focusout", onFocusOut);
    });

    // `keyed` so the element is captured as a plain value, not re-read
    // reactively. Without it, `target` stayed bound to `activeEl()` for the
    // balloon's whole life: any position update still in flight when the tip
    // was dismissed read the freshly-nulled signal and threw
    // `Cannot read properties of null (reading 'getBoundingClientRect')`.
    // `keyed` also re-creates the balloon when the cursor moves straight
    // from one `[data-tip]` to another, which is what we want anyway — a
    // new anchor needs its own `autoUpdate`, not a mutated reference.
    return (
        <Show when={activeEl()} keyed>
            {(el) => <TipBalloon target={el} text={text()} />}
        </Show>
    );
};

StatusBarTip.displayName = "StatusBarTip";
