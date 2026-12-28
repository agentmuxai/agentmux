// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Modal — the canonical dialog primitive.
 *
 * One modal system for the whole app. The `scope` prop selects what
 * region the modal *locks* — the window, a tab, or a single pane.
 * Mount point, backdrop extent, `inert` boundary, scroll lock, and
 * the modal stack are all consequences of that scope.
 *
 * Scope model:
 * - `window` — Portal into the originating window's `document.body`.
 *   Inert = the body's element children; backdrop covers the full
 *   window.
 * - `tab`   — mounts into the active tab's content root, supplied by a
 *   `TabModalScope` context. Inert = that tab's content; the tab bar +
 *   other tabs stay live. Falls back to `window` (with a console.warn)
 *   when no provider is present.
 * - `pane`  — mounts into a pane root supplied by a `PaneModalScope`
 *   context. Inert = that pane only. The infrastructure is wired even
 *   though no in-tree caller uses it yet — pane-scoped modals (e.g. a
 *   launch flow that should only lock its own agent pane) plug in by
 *   adding a `<PaneModalScope.Provider>` at the pane root and passing
 *   `scope="pane"`.
 *
 * Features:
 * - Focus trap via sentinel spans, focus save/restore on close.
 * - ARIA labelling — auto-generated title id shared between the
 *   dialog root and a nested `ModalHeader` via `ModalTitleIdContext`.
 * - Pane-overlay clip — registers the modal's rect with the backend
 *   so native browser-pane HWNDs paint transparent under the modal
 *   (`SPEC_MODAL_PANE_CLIP_2026_04_24.md`).
 * - Motion: the entrance/exit animations declare a reduced treatment
 *   (modal.scss), dormant under the motion policy (motion/motion.ts).
 * - `closeOnBackdropClick={false}` nudges the panel's
 *   `[data-modal-dismiss]` control instead of silently swallowing
 *   the click.
 *
 * History (relevant when reading older PRs / specs): this file is the
 * descendant of two prior implementations — `modal.tsx` (v1, single
 * Portal into `document.body`) and the old `modal-v2` component (added the chrome
 * slot system + paint gate). Both are gone; the surviving file is the
 * canonical one. Older specs reference "modal-v2"; treat that as a
 * pointer to this file. Design rationale for the scope axis lives in
 * `SPEC_UNIFIED_MODAL_SYSTEM_2026_05_21.md`.
 *
 * Consumes design tokens from `theme.scss`:
 *   --z-modal, --shadow-modal, --shadow-focus-ring, --radius-lg,
 *   --motion-fast, --motion-base, --space-*
 *
 * This file used to also carry the modal stack, region-lock manager,
 * focus-trap DOM utilities, backdrop-dismiss nudge helper, the
 * ModalHeader/ModalBody/ModalFooter subcomponents, and ConfirmModal.
 * Those are now split out (./modal-stack, ./modal-region-lock,
 * ./modal-focus-trap, ./modal-dismiss-nudge, ./modal-parts,
 * ./confirm-modal) — all but ConfirmModal re-exported below so every
 * external import path keeps resolving unchanged; import ConfirmModal from
 * ./confirm-modal (it imports this file, so it can't be re-exported here
 * without an import cycle).
 */

import {
    createContext,
    createEffect,
    createSignal,
    createUniqueId,
    JSX,
    onCleanup,
    onMount,
    Show,
    useContext,
    type Accessor,
    type Component,
} from "solid-js";
import { Portal } from "solid-js/web";

import { carryPaneScope } from "@/app/backdrop/overlay-scope";
import { afterPaint } from "@/perf/instant-path";
import { holdFloatersBelowModal } from "@/app/platform/modal-floaters";
import { usePaneOverlay } from "@/app/platform/pane-overlay";
import { setThemeScopeActive } from "@/app/store/theme-scope";

import { nudgeDismissControl } from "./modal-dismiss-nudge";
import { fadeOutBackdrop } from "./modal-exit-fade";
import { createBackdropDismiss, createModalCaret, type ModalCaret } from "./modal-caret";
import { firstFocusable, lastFocusable } from "./modal-focus-trap";
import { holdCaret } from "./modal-caret-guard";
import { FocusSentinel, ModalTitleIdContext } from "./modal-parts";
import { acquireRegionLock, releaseRegionLock } from "./modal-region-lock";
import { push, remove, isReachable, type StackEntry } from "./modal-stack";

import { CloseButton } from "./ui";
import { countWindowModal } from "./window-modals";
import "./modal.scss";

export { ModalHeader, ModalBody, ModalFooter } from "./modal-parts";

// ── Scope ────────────────────────────────────────────────────────────────────

/** What region a modal locks. See spec §3. */
export type ModalScope = "window" | "tab" | "pane";

// ── Contexts ─────────────────────────────────────────────────────────────────

/**
 * `TabModalScope` — a provider rendered inside a tab's content root
 * supplies the element a `scope="tab"` modal should mount into. The
 * slimmed-down successor to `TabModalLayer` (spec §7): instead of the
 * layer owning a request signal + render dispatch, it just exposes its
 * mount node and the unified `<Modal>` portals into it.
 *
 * Value is an accessor so the mount node can resolve lazily — the
 * provider may not have a ref on first render.
 */
type ModalScopeMount = Accessor<HTMLElement | null | undefined>;

export const TabModalScope = createContext<ModalScopeMount | undefined>(undefined);

/**
 * `PaneModalScope` — same pattern as `TabModalScope`, for `scope="pane"`.
 * A pane/block root renders this provider; an in-pane `<Modal>` resolves
 * its mount node + inert region from it. No caller today (spec §3) — the
 * capability is built so the inert/stack design accounts for it.
 */
export const PaneModalScope = createContext<ModalScopeMount | undefined>(undefined);

/**
 * Every modal rendered under a `true` provider is operator-only, whatever its
 * own `operatorOnly` says. The pane-request host provides it, so a sign-in or
 * OAuth form raised for a pane can't be left reachable by an agent's UI tool
 * because one caller forgot the prop (view/agent/pane-requests).
 */
export const OperatorOnlyModals = createContext(false);

// ── Pane airspace clip ───────────────────────────────────────────────────────
// Native browser-pane HWNDs composite above the HTML renderer, so CSS
// z-index can't stack a modal over a visible pane. `usePaneOverlay`
// registers the modal-root rect with the backend, which subtracts it
// from every pane's Win32 region so the pane's HWND paints transparent
// where the modal is. Rendered inside <Show> so registration is bound
// to the modal's open/close lifecycle, not its component instance.
// Full rationale: docs/specs/SPEC_MODAL_PANE_CLIP_2026_04_24.md.

//
// The same component gives the root its pane's colours. A dialog about a pane is mounted inside the pane, so it
// already reads the pane's ink; with the pane's scope for a panel (`carryPaneScope`), its surface is the pane's
// overlay layer, a step above the pane it covers (SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md §7.4). A dialog that
// is mounted outside every pane (window or tab scope), or in a pane with no backdrop, is left as it was.

const ModalRootBindings: Component<{
    getEl: Accessor<HTMLElement | null | undefined>;
    /** The element whose rect is cut out of native browser panes: the root, or the panel of a modal with no backdrop. */
    getClipEl: Accessor<HTMLElement | null | undefined>;
    mount: HTMLElement;
    paintFirst?: boolean;
    scope: ModalScope;
    pinsStayAbove?: boolean;
}> = (p) => {
    usePaneOverlay(p.getClipEl, p.paintFirst ? { firstReadAfterLayout: true } : undefined);
    // A floater set to stay on top would cover a tab or window modal (it is its own OS window): it steps under for now.
    if (p.scope !== "pane" && !p.pinsStayAbove) onCleanup(holdFloatersBelowModal());
    if (p.scope === "window") onCleanup(countWindowModal());
    onMount(() => {
        const el = p.getEl();
        const stop = el ? carryPaneScope(el, p.mount) : undefined;
        if (stop) onCleanup(stop);
    });
    return null;
};

/**
 * Resolve the document the modal should mount into. Uses the currently
 * focused element's `ownerDocument` so a modal opened from a click in
 * the N-th CEF window mounts into that window's DOM, not the main
 * window's. Used for `window` scope.
 */
function resolveMountDocument(): Document {
    const active = typeof document !== "undefined" ? document.activeElement : null;
    return active?.ownerDocument ?? document;
}

// ── Modal ────────────────────────────────────────────────────────────────────

export interface ModalProps {
    open: boolean;
    onClose: () => void;
    /**
     * What region the modal locks. See spec §3. Default `"window"`.
     * - `window` — portals to the window body; locks the whole window.
     * - `tab`    — mounts into the active tab's content (TabModalScope).
     * - `pane`   — mounts into a pane root (PaneModalScope).
     * `tab`/`pane` fall back to `window` with a console.warn when no
     * matching scope provider is present.
     */
    scope?: ModalScope;
    /** Backdrop click closes. Default `true`. When `false`, a backdrop
     *  click nudges the panel's `[data-modal-dismiss]` control instead
     *  of dismissing (spec §9). */
    closeOnBackdropClick?: boolean;
    /** ESC closes. Default `true`. ESC always targets the reachable
     *  topmost modal regardless of `closeOnBackdropClick`. */
    closeOnEscape?: boolean;
    /** Width preset. `fit` = auto. Default `md`. */
    size?: "sm" | "md" | "lg" | "xl" | "fit";
    /** Vertical placement of the panel. `center` (default) centers
     *  with the grid; `top` anchors near the top of the region, 15% of
     *  its height down; `dropdown` hangs from the top edge, horizontally
     *  centred, like VS Code's command palette. */
    placement?: "center" | "top" | "dropdown";
    /** What is behind the panel. `dim` (default) dims and blurs the region; `none` leaves it as it was, and cuts
     *  only the panel's own rectangle out of native browser panes. A click on the empty region still closes the
     *  modal and does nothing else. The command palette hangs from the top bar this way. */
    backdrop?: "dim" | "none";
    /** Floating panes set to stay on top stay there while this is open: for a light panel that a press closes (the command
     *  palette). Any other tab or window modal takes them under its window, so none of them covers it. */
    pinsStayAbove?: boolean;
    /** The modal answers a press before anything else: its clip rectangle is read after the frame's layout, and on close
     *  the page's lock and the caret's return follow the frame that removed it, not the key's task. For a surface the person opens and closes by keystroke (the command palette). */
    paintFirst?: boolean;
    /** The modal is built once and kept in the page, hidden and inert, while it is closed: opening only shows it (the
     *  lock, the stack, the caret and the airspace clip start then) and closing hides it again. For a surface whose
     *  first frame must not wait for its building (the command palette). Window scope only: it is built into the window's
     *  body when the component is created. */
    keepMounted?: boolean;
    /** Whether opening it locks the region behind it: its scroll, and `inert` on what is in it. Default: a pane modal locks
     *  its pane, a tab or window modal locks nothing. `inert` makes the browser work out the style of everything it covers
     *  again, on the open and on the close, which on a tab or window of tens of thousands of elements is hundreds of
     *  milliseconds. Without it a press outside the panel still lands on the backdrop (which closes the modal), Tab is held
     *  by the sentinels, the caret by modal-caret-guard.ts, and the panes' own focus code and the composer's stand back
     *  while a modal covers them (focusManager, `modalCovers`). */
    lockPage?: boolean;
    /** The modal is mounted over part of a pane, and the rest of the pane stays live: Tab may leave the dialog (no
     *  sentinels hold it) and it isn't announced as modal. */
    coversPart?: boolean;
    /** Optional extra class on the panel — lets a caller apply
     *  component-specific layout without sidestepping the primitive. */
    panelClass?: string;
    /** Renders an X close button in the top-right corner of the panel.
     *  Clicking it invokes `onClose`. The X carries `data-modal-dismiss`
     *  so a rejected backdrop click nudges it (spec §9). */
    showCloseButton?: boolean;
    /** Override aria-labelledby. By default resolves from a nested ModalHeader. */
    ariaLabel?: string;
    ariaLabelledBy?: string;
    ariaDescribedBy?: string;
    /** Element (or accessor) to focus on open. Defaults to the panel's
     *  `[data-modal-initial-focus]` element, then the first focusable. */
    initialFocus?: HTMLElement | (() => HTMLElement | null);
    /** A prompt addressed to the person at the keyboard (an approval, a grant, a
     *  "use this secret"): its answer is recorded as theirs. Marks the root
     *  `data-operator-only`, which agents' UI query and click leave out and
     *  refuse, whoever has focus (`crates/cef/.../scripts/query.js`). */
    operatorOnly?: boolean;
    /** Called with the mounted `.modal-root` element (and `null` on unmount).
     *  For a caller that needs to observe/query the modal's own rendered
     *  content directly — e.g. ModalLayer's backdrop-dismissibility check —
     *  without assuming exactly where in the DOM tree `<Portal>` places it
     *  relative to whatever ref the caller already holds (it's not always a
     *  direct child — Portal/Show wrapping can interpose nodes). */
    rootRef?: (el: HTMLDivElement | null) => void;
    children: JSX.Element;
}

/** A scoped modal with no provider locks the whole window: a wiring bug. A
 *  warning in a release build, an error with a stack in dev. */
function reportFallback(message: string): void {
    if (import.meta.env.DEV) console.error(message, new Error("modal scope fallback").stack);
    else console.warn(message);
}

/**
 * The end of a modal's close: `unmount` takes it off the screen, the page's lock is released and the caret goes back.
 * A `paintFirst` modal's lock and caret follow the frame that shows it gone. What the key asked for next (a command the
 * palette ran) is asked for after this, so it finds the page live and the caret where it put it: the caret goes back
 * only if nothing took it meanwhile.
 */
function closeWith(paintFirst: boolean | undefined, region: HTMLElement | null, caret: ModalCaret, unmount: () => void): void {
    const release = (): void => region && releaseRegionLock(region);
    if (!paintFirst) {
        release();
        unmount();
        return caret.closed();
    }
    unmount();
    afterPaint(() => {
        release();
        caret.closed({ onlyIfFree: true });
    });
}

/**
 * A kept modal was built before the dialogs that open after it, so it sits before them in the body and, at the same
 * z-index, would show under them: it goes last, as a modal that mounts on open does. Moving a node keeps what is in it.
 */
function bringToFront(root: HTMLElement | undefined, mount: HTMLElement): void {
    let node: HTMLElement | null = root ?? null;
    while (node && node.parentElement !== mount) node = node.parentElement;
    if (node && mount.lastElementChild !== node) mount.append(node);
}

/**
 * ARIA labelling precedence: only one of aria-label / aria-labelledby should be set. `aria-labelledby` wins over
 * `aria-label` per the ARIA spec, so sending both would ignore the caller's explicit `ariaLabel`. Fall through: explicit
 * labelledby → explicit label → auto-wired via the ModalHeader's context-shared id. (Ported.)
 */
function labelledBy(props: Pick<ModalProps, "ariaLabelledBy" | "ariaLabel">, defaultTitleId: string): string | undefined {
    if (props.ariaLabelledBy) return props.ariaLabelledBy;
    if (props.ariaLabel) return undefined; // label wins when no labelledby
    return defaultTitleId;
}

export const Modal: Component<ModalProps> = (props) => {
    const id = createUniqueId();
    const defaultTitleId = `modal-title-${id}`;

    // Resolve the scope contexts at component-creation time (must be
    // called during the synchronous render of a tracking scope). The
    // accessors themselves are read lazily inside `openModal`.
    const tabMount = useContext(TabModalScope);
    const [paneMount, forcedOperatorOnly] = [useContext(PaneModalScope), useContext(OperatorOnlyModals)] as const;

    let panelRef: HTMLDivElement | undefined;
    let rootRef: HTMLDivElement | undefined;
    // The airspace clip: the whole root, or only the panel when there is no backdrop to clip around.
    const clipEl = () => (props.backdrop === "none" ? panelRef : rootRef);
    // Taking the caret on open and giving it back on close (modal-caret.ts).
    const caret = createModalCaret(
        () => panelRef,
        () => props.initialFocus
    );

    // Cached on open so close targets what open acquired, even if focus or context moved.
    let lockRegion: HTMLElement | null = null;
    let mountNode: HTMLElement | null = null;
    let stackEntry: StackEntry | null = null;
    let releaseCaretGuard: (() => null) | null = null; // while open with the page live (modal-caret-guard.ts)

    const [mounted, setMounted] = createSignal(false);
    // The node the Portal mounts into. Set by `openModal` once the scope
    // is resolved; `<Portal mount>` is read after `mounted()` flips true.
    const [portalMount, setPortalMount] = createSignal<HTMLElement | null>(null);
    // Resolved scope — may differ from `props.scope` when a tab/pane modal
    // falls back to window (no provider). Drives `data-scope` so the CSS
    // positioning matches where the modal actually mounted.
    const [resolvedScope, setResolvedScope] = createSignal<ModalScope>("window");
    // The scope asked for, when it fell back to window for want of a provider: marked on the root
    // (`data-scope-fallback`) so a pane modal that locks the whole window is easy to find, and reported in dev.
    const [fellBackFrom, setFellBackFrom] = createSignal<ModalScope | null>(null);

    // The scope this modal renders into: the Portal mount node and the lock region (inerted; the backdrop is sized to
    // it). `window`: the window body for both. `tab`/`pane`: the context-supplied node for both; with no provider, or
    // none yet, it falls back to window with a console.warn (an un-hosted scoped modal is a wiring bug, not a crash).
    const resolveScope = (): { scope: ModalScope; mount: HTMLElement; region: HTMLElement; fellBackFrom?: ModalScope } => {
        const requested = props.scope ?? "window";
        const fallback = (missing: string): string =>
            `[modal] scope="${requested}" used with no <${missing}> provider (or it has no ` +
            `mount node yet) — falling back to scope="window".`;

        if (requested === "tab") {
            const node = tabMount?.();
            if (node) return { scope: "tab", mount: node, region: node };
            reportFallback(fallback("TabModalScope"));
        } else if (requested === "pane") {
            const node = paneMount?.();
            if (node) return { scope: "pane", mount: node, region: node };
            reportFallback(fallback("PaneModalScope"));
        }

        const body = resolveMountDocument().body;
        return { scope: "window", mount: body, region: body, fellBackFrom: requested === "window" ? undefined : requested };
    };

    if (props.keepMounted) setPortalMount(resolveMountDocument().body);

    // Track `open` changes to run the open/close lifecycle.
    createEffect(() => {
        if (props.open && !mounted()) {
            openModal();
        } else if (!props.open && mounted()) {
            closeModal();
        }
    });

    onCleanup(() => {
        if (mounted()) closeModal();
    });

    const openModal = (): void => {
        caret.remember();

        const resolved = resolveScope();
        mountNode = resolved.mount;
        lockRegion = (props.lockPage ?? resolved.scope === "pane") ? resolved.region : null;
        setPortalMount(mountNode);
        if (props.keepMounted) bringToFront(rootRef, mountNode);
        setResolvedScope(resolved.scope);
        setFellBackFrom(resolved.fellBackFrom ?? null);

        // Acquire the per-region scroll + inert lock. Reference-counted per lock-region element: the first modal in a
        // region performs the real lock, later ones bump the count, and it stays until the last one there closes.
        if (lockRegion) acquireRegionLock(lockRegion);

        // Register in the scope-aware stack so ESC / backdrop dispatch
        // to the reachable topmost.
        stackEntry = { id, scope: resolved.scope, lockEl: resolved.region, close: props.onClose };
        push(stackEntry);
        releaseCaretGuard = lockRegion ? null : holdCaret({ root: () => rootRef, panel: () => panelRef, entry: () => stackEntry });

        setMounted(true);
        caret.opened(resolved.scope, resolved.region);
    };

    const closeModal = (): void => {
        fadeOutBackdrop(rootRef, mountNode); remove(id); // the dim fades, not one frame: modal-exit-fade.ts
        stackEntry = null;
        releaseCaretGuard = releaseCaretGuard?.() ?? null;

        // Release the region's lock; the last modal in it also restores scroll and clears inert.
        const region = lockRegion;
        lockRegion = null;
        mountNode = null;
        closeWith(props.paintFirst, region, caret, () => {
            setMounted(false);
            if (!props.keepMounted) setPortalMount(null);
        });
    };

    // Key handling. ESC fires on the *reachable topmost* — modals lower
    // in the stack, or shadowed by a higher overlapping modal, stay open.
    const handleKeyDown = (ev: KeyboardEvent): void => {
        if (ev.key !== "Escape") return;
        // Escape while text is being composed (an IME) cancels the composition: it is not for the dialog.
        if (ev.isComposing) return;
        if (props.closeOnEscape === false) return;
        if (!stackEntry || !isReachable(stackEntry)) return;
        ev.preventDefault();
        ev.stopPropagation();
        props.onClose();
    };

    // Backdrop handling. Only acts when this modal is the reachable
    // topmost. When `closeOnBackdropClick` is false the click does not
    // dismiss — it nudges the panel's `[data-modal-dismiss]` control. The
    // press that takes the person to a waiting modal's pane does neither.
    const backdrop = createBackdropDismiss(caret.waiting, (ev) => {
        if (!stackEntry || !isReachable(stackEntry)) return;
        // Only the backdrop itself, not a click bubbling up from the
        // panel. The panel is a sibling of the backdrop, so the simplest
        // correct test is `target === currentTarget`.
        if (ev.target !== ev.currentTarget) return;
        if (props.closeOnBackdropClick === false) return nudgeDismissControl(panelRef);
        props.onClose();
    });

    // Sentinel focus trap. Focusing a sentinel bounces focus to the
    // opposite end of the panel so Tab and Shift+Tab both wrap inside
    // the dialog without escaping into the region behind. (Ported.)
    const onSentinelStartFocus = (): void => {
        if (!panelRef) return;
        (lastFocusable(panelRef) ?? panelRef).focus();
    };

    const onSentinelEndFocus = (): void => {
        if (!panelRef) return;
        (firstFocusable(panelRef) ?? panelRef).focus();
    };

    const labelledById = (): string | undefined => labelledBy(props, defaultTitleId);

    return (
        <Show when={(mounted() || props.keepMounted) && portalMount()}>
            {(mount) => (
                <Portal mount={mount()}>
                    <ModalTitleIdContext.Provider value={defaultTitleId}>
                        <div
                            ref={(el) => {
                                rootRef = el;
                                setThemeScopeActive(el, true);
                                if (props.coversPart) el.setAttribute("aria-modal", "false");
                                props.rootRef?.(el);
                                onCleanup(() => props.rootRef?.(null));
                            }}
                            class="modal-root"
                            data-theme-scope
                            data-scope={resolvedScope()}
                            data-scope-fallback={fellBackFrom() ?? undefined}
                            data-placement={props.placement ?? "center"}
                            data-backdrop={props.backdrop === "none" ? "none" : undefined}
                            data-operator-only={props.operatorOnly || forcedOperatorOnly ? "" : undefined}
                            data-closed={props.keepMounted && !mounted() ? "" : undefined} inert={props.keepMounted && !mounted()}
                            role="dialog"
                            aria-modal="true"
                            aria-label={props.ariaLabelledBy ? undefined : props.ariaLabel}
                            aria-labelledby={labelledById()}
                            aria-describedby={props.ariaDescribedBy}
                            tabIndex={-1}
                            onKeyDown={handleKeyDown}
                        >
                            <Show when={mounted()}><ModalRootBindings getEl={() => rootRef} getClipEl={clipEl} mount={mount()} paintFirst={props.paintFirst} scope={resolvedScope()} pinsStayAbove={props.pinsStayAbove} /></Show>
                            <div class="modal-backdrop" onPointerDown={backdrop.press} onClick={backdrop.click} />
                            <FocusSentinel off={props.coversPart} onFocus={onSentinelStartFocus} />
                            <div
                                ref={panelRef}
                                class={`modal-panel ${props.panelClass ?? ""}`}
                                data-size={props.size ?? "md"}
                                tabIndex={-1}
                            >
                                <Show when={props.showCloseButton}>
                                    <CloseButton
                                        tooltip={false}
                                        class="modal-panel-close-btn"
                                        data-modal-dismiss
                                        onClick={() => props.onClose()}
                                    />
                                </Show>
                                {props.children}
                            </div>
                            <FocusSentinel off={props.coversPart} onFocus={onSentinelEndFocus} />
                        </div>
                    </ModalTitleIdContext.Provider>
                </Portal>
            )}
        </Show>
    );
};
