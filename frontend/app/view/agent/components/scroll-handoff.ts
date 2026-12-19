// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Scroll hand-off from a capped preview box to the agent pane
 * (SPEC_TOOL_PREVIEW_SCROLL_CHAINING_2026_07_03.md Phase 2; shared by every
 * capped transcript box per SPEC_AGENT_PANE_PREVIEW_CLEANUPS_2026_09_26.md §2),
 * with a short "skid" (`agent:previewskidnotches` notches, 2 by default) at the box's edge
 * (SPEC_TOOL_PREVIEW_WHEEL_EDGE_SKID_2026_09_27.md).
 *
 * Native scroll chaining latches a wheel gesture to the inner box, so reaching
 * its edge mid-gesture either dead-ends or jerks the pane (found live; Phase 1,
 * CSS only, was not enough). So the box sets `overscroll-behavior: contain` —
 * which blocks the browser's own relay unconditionally — and this listener
 * does the relay by hand. Bubbling doesn't help: `contain` isn't an
 * event-propagation setting.
 *
 * The skid: when the wheel has scrolled a box to its edge, the next few notches
 * (the setting) are absorbed (nothing moves, a line shows on that edge), and only
 * the one after scrolls the pane — so the end of a preview is felt, and the
 * notches meant for it don't run on into the pane. A trackpad or
 * high-resolution wheel is absorbed until its gesture pauses. This is the
 * browsers' own wheel-latching rule, done by hand because `contain` takes the
 * browser's out of the loop.
 *
 * A box the wheel scrolled holds it, and a new wheel gesture that starts over a
 * preview at an edge does too. A box the wheel passes over during an active
 * gesture (its content fits, or it was already at that edge) hands every notch
 * straight on, so a pane scrolled with the pointer at rest has no dead spots
 * where previews slide under it (amended 2026-11-16, §9 of the skid spec).
 */

import { getSettingsKeyAtom } from "@/app/store/global";
import { onCleanup } from "solid-js";
import { scrollTranscriptBy } from "../scroll/one-way-flow";
import { canMove, hasRoom, planPanelWheel } from "./panel-wheel";

/** A continuous gesture (trackpad, high-res wheel) at the edge is absorbed
 *  until this long passes between two of its events: momentum arrives every
 *  frame, so a quarter second of silence means the gesture ended. */
export const SKID_GESTURE_IDLE_MS = 250;
/** The setting for how many notches of a notched wheel the edge absorbs before the pane moves. */
export const SKID_NOTCHES_SETTING = "agent:previewskidnotches";
/** The notches absorbed when the setting is unset or not a whole number from 0 up. */
export const SKID_NOTCHES_DEFAULT = 2;
/** The most the setting can ask for; more is this. */
export const SKID_NOTCHES_MAX = 10;

/** Setting -> notches absorbed: a whole number from 0 (no skid) up, held to the maximum; anything else is the default. */
export function resolveSkidNotches(setting: unknown): number {
    return typeof setting === "number" && Number.isInteger(setting) && setting >= 0
        ? Math.min(setting, SKID_NOTCHES_MAX)
        : SKID_NOTCHES_DEFAULT;
}
/** How long the edge line stays on after the last absorbed notch, so it reads
 *  as one indicator for the whole skid. */
export const SKID_FLASH_MS = 300;
/** Chromium's `wheelDeltaY` for one notch of a standard wheel. */
const WHEEL_NOTCH = 120;

export type SkidPhase = "armed" | "skidding" | "spent";

export interface WheelSkid {
    /** The box the last wheel event was over, or null. */
    box: object | null;
    dir: -1 | 0 | 1;
    phase: SkidPhase;
    /** Notches absorbed in this skid so far. */
    absorbed: number;
    /** `timeStamp` of the last wheel event over `box`. */
    lastAt: number;
    /** The wheel has scrolled `box` itself since it came over it. Only then does the box's edge hold the
     *  wheel during an active gesture. A new gesture may hold a box at its edge
     *  even when it has nothing to scroll. */
    scrolled: boolean;
    /** The current gesture began over this box at an edge, so it holds even when the box has no room. */
    holds: boolean;
    /** Whether `lastAt` belongs to an active gesture rather than the idle sentinel. */
    gesture: boolean;
    /** Where `box` was scrolled to when the last wheel event was left to it, or null when that event was
     *  absorbed or handed on. A box found somewhere else at the next event was scrolled by the wheel. Leaving
     *  an event to the box does not prove it: the browser may still be giving the gesture to the pane it
     *  started over, and a log that follows its output moves with no wheel at all. */
    leftAt: number | null;
    /** A spent skid has forwarded at least one notch; only then does a pause start a new skid over the preview
     *  instead of letting the next slow notch get past the edge. */
    forwarded: boolean;
}

export const SKID_IDLE: WheelSkid = { box: null, dir: 0, phase: "armed", absorbed: 0, lastAt: 0, scrolled: false, holds: false, gesture: false, leftAt: null, forwarded: false };

export interface SkidInput {
    box: object;
    dir: -1 | 1;
    deltaY: number;
    /** The box's `scrollTop` now. */
    scrollTop: number;
    /** The box can't scroll further in `dir`. */
    atEdge: boolean;
    /** Notches of a notched wheel the edge absorbs; 0 hands every notch straight on. */
    limit: number;
    /** Whole notches this event carries, or null for continuous input. */
    notches: number | null;
    timeStamp: number;
    /** Whether a new gesture over this box may start an edge skid. */
    gestureStart: boolean;
}

/** `absorbed` on a forward: this event also used up part of the skid, so the
 *  edge still flashes. */
type SkidAction = { kind: "native" } | { kind: "absorb" } | { kind: "forward"; deltaY: number; absorbed?: true };

/** One wheel event over a box: what happens to it, and the next state. Pure. */
export function nextSkid(prev: WheelSkid, input: SkidInput): { state: WheelSkid; action: SkidAction } {
    // What the wheel did over another box says nothing about this one.
    const sameBox = prev.box === input.box;
    const newGesture = !prev.gesture || input.timeStamp - prev.lastAt >= SKID_GESTURE_IDLE_MS;
    const scrolled = sameBox && (prev.scrolled || (prev.leftAt !== null && Math.abs(input.scrollTop - prev.leftAt) >= 1));
    const moved = prev.leftAt !== null && Math.abs(input.scrollTop - prev.leftAt) >= 1;
    const holds = (sameBox && (prev.holds || moved)) || (newGesture && input.gestureStart && input.atEdge);
    const base = { box: input.box, dir: input.dir, lastAt: input.timeStamp, gesture: true, scrolled, holds, leftAt: null, forwarded: false };
    // A box with room left scrolls itself, whatever the limit: 0 only removes the absorbing at the edge.
    if (!input.atEdge) return { state: { ...base, phase: "armed", absorbed: 0, leftAt: input.scrollTop }, action: { kind: "native" } };
    // A preview found at an edge during an active gesture is passing over; a
    // gesture that starts there may hold it via `holds`.
    if (input.limit <= 0 || !holds) return { state: { ...base, phase: "armed", absorbed: 0 }, action: { kind: "forward", deltaY: input.deltaY } };

    if (input.notches !== null) {
        // A spent notched skid that has already forwarded a notch re-arms when a new gesture
        // starts over the preview, so every later spin feels its edge. A skid that has not
        // forwarded yet keeps forwarding on the next slow notch, so a slow spin gets past the
        // edge; a skidding count survives pauses until the limit.
        const sameDir = sameBox && prev.dir === input.dir;
        const rearm = prev.phase === "spent" && newGesture && prev.forwarded;
        const phase = !sameDir || rearm ? "armed" : prev.phase;
        const already = phase === "skidding" ? prev.absorbed : 0;
        if (phase === "spent") {
            return { state: { ...base, phase, absorbed: already, forwarded: true }, action: { kind: "forward", deltaY: input.deltaY } };
        }
        // Absorb up to `limit` notches in all, and pass on any further
        // notches this event coalesced (wheelDeltaY ±360 is three of them).
        const take = Math.max(0, Math.min(input.notches, input.limit - already));
        const absorbed = already + take;
        const rest = (input.deltaY * (input.notches - take)) / input.notches;
        const state: WheelSkid = { ...base, phase: absorbed >= input.limit ? "spent" : "skidding", absorbed, forwarded: rest !== 0 };
        if (rest === 0) return { state, action: { kind: "absorb" } };
        return { state, action: take > 0 ? { kind: "forward", deltaY: rest, absorbed: true } : { kind: "forward", deltaY: rest } };
    }
    // Turning the wheel round starts the hold over.
    const phase = sameBox && prev.dir === input.dir ? prev.phase : "armed";
    const already = sameBox && phase === "skidding" ? prev.absorbed : 0;
    if (phase === "spent") return { state: { ...base, phase, absorbed: already, forwarded: true }, action: { kind: "forward", deltaY: input.deltaY } };
    // Continuous: absorb until the gesture pauses, then the next event moves the pane.
    if (phase === "skidding" && input.timeStamp - prev.lastAt >= SKID_GESTURE_IDLE_MS) {
        return { state: { ...base, phase: "spent", absorbed: already, forwarded: true }, action: { kind: "forward", deltaY: input.deltaY } };
    }
    return { state: { ...base, phase: "skidding", absorbed: already }, action: { kind: "absorb" } };
}

/** Whole notches in a wheel event, or null when it's continuous input. */
function wheelNotches(e: WheelEvent): number | null {
    // Non-standard, but present in Chromium (our only engine); absent → continuous.
    const raw = (e as WheelEvent & { wheelDeltaY?: number }).wheelDeltaY;
    if (typeof raw === "number" && raw !== 0 && raw % WHEEL_NOTCH === 0) return Math.abs(raw) / WHEEL_NOTCH;
    if (e.deltaMode !== WheelEvent.DOM_DELTA_PIXEL) return 1;
    return null;
}

/** What a box did with each wheel event it saw, for the dev-mode wheel diagnostic (scroll/wheel-diag.ts). Per event, so
 *  a gesture of events closer together than the diagnostic's settle delay keeps each one's own result. */
const handoffs = new WeakMap<object, "native" | "absorb" | "forward">();
export function recordHandoff(e: object, action: "native" | "absorb" | "forward"): void {
    handoffs.set(e, action);
}
export function handoffOf(e: object): "native" | "absorb" | "forward" | null {
    return handoffs.get(e) ?? null;
}

/** The wheel events this file made to tell a pane about a gesture it relayed: the pane's own skid reset ignores them. */
const relayed = new WeakSet<Event>();

/**
 * A box outside the transcript (the hover panel, rendered at the document body) moves the transcript itself, so
 * the wheel never passed through it: the follow-scroll listens for wheels on the transcript, and without this a
 * wheel-up over the panel would move a following transcript with no gesture noted and the follower would pin it
 * back to the bottom. A box inside the transcript needs nothing: its wheel bubbles through the pane.
 */
function relayGesture(pane: HTMLElement, e: WheelEvent, deltaY: number): void {
    const event = new WheelEvent("wheel", { deltaY, deltaMode: e.deltaMode, bubbles: true });
    relayed.add(event);
    pane.dispatchEvent(event);
}

// One skid state per pane (there's one pointer), and the boxes taking part.
const skids = new WeakMap<HTMLElement, WheelSkid>();
const boxes = new WeakSet<Element>();
const watchedPanes = new WeakSet<HTMLElement>();

/** A wheel over the pane but outside every box clears the box hold while
 * retaining the gesture timestamp, so a preview sliding under a resting
 * pointer does not start a skid. A pause starts a new gesture. Passive: it
 * never cancels. */
function watchPane(pane: HTMLElement): void {
    if (watchedPanes.has(pane)) return;
    watchedPanes.add(pane);
    pane.addEventListener(
        "wheel",
        (e: WheelEvent) => {
            if (e.ctrlKey || e.metaKey || e.deltaY === 0 || relayed.has(e)) return;
            for (let n = e.target as Element | null; n && n !== pane; n = n.parentElement) {
                if (boxes.has(n)) return;
            }
            skids.set(pane, { ...SKID_IDLE, gesture: true, lastAt: e.timeStamp });
        },
        { capture: true, passive: true },
    );
}

interface ScrollHandoffOptions {
    /** The transcript the box hands scroll to, for a box that is not inside it: the hover panel is rendered at the
     *  document body, so its wheel never chains to the pane it sits over. Absent: the box's own `.agent-document`. */
    pane?: () => HTMLElement | null | undefined;
    /** The box is the hover panel, whose wheel stays in it whenever it, or a part inside it, scrolls the wheel's way
     *  (panel-wheel.ts): no skid, and no hand-off at an end. A panel with nothing to scroll still hands on. */
    keepWheel?: boolean;
}

/**
 * The ref callback for a capped transcript preview box: a tool's log, a jekt's
 * body or raw payload, a context delivery's text. It hands scroll to the pane at
 * the box's edges, and skids at an edge the wheel scrolled the box to, so every
 * preview holds the wheel the same way. The box takes the
 * `transcript-preview-box` mixin (_document-nodes.scss) for its cap and
 * `overscroll-behavior: contain`. Call it in a component, so the hand-off is
 * removed with it.
 */
export function previewBox(opts: ScrollHandoffOptions = {}): (el: HTMLElement) => void {
    return (el) => onCleanup(attachScrollHandoff(el, opts));
}

/** Returns the cleanup. The box must carry `overscroll-behavior: contain`. */
export function attachScrollHandoff(el: HTMLElement, opts: ScrollHandoffOptions = {}): () => void {
    boxes.add(el);
    el.classList.add("scroll-handoff-box");
    const paneOf = (): HTMLElement | null | undefined => opts.pane?.() ?? el.closest<HTMLElement>(".agent-document");
    const initialPane = paneOf();
    if (initialPane) watchPane(initialPane);

    let flashTimer: ReturnType<typeof setTimeout> | undefined;
    const flash = (dir: -1 | 1): void => {
        el.classList.toggle("scroll-handoff-skid--top", dir < 0);
        el.classList.toggle("scroll-handoff-skid--bottom", dir > 0);
        clearTimeout(flashTimer);
        flashTimer = setTimeout(() => el.classList.remove("scroll-handoff-skid--top", "scroll-handoff-skid--bottom"), SKID_FLASH_MS);
    };

    /** The hover panel keeps a wheel it can scroll: the browser's own scroll, or a part's by hand, or none at an end. */
    const keepInPanel = (e: WheelEvent): boolean => {
        const plan = planPanelWheel(el, e.target as Element | null, e);
        if (!plan) return false;
        recordHandoff(e, plan.kind === "native" ? "native" : "absorb");
        if (plan.kind === "native") return true;
        e.preventDefault();
        if (plan.kind === "move") plan.el[plan.axis === "y" ? "scrollTop" : "scrollLeft"] += plan.by;
        return true;
    };

    /** The notches the edge absorbs, as the setting said when the gesture under way began. */
    let limit: number | undefined;
    const onWheel = (e: WheelEvent): void => {
        // Ctrl/⌘+wheel is a ZOOM gesture (the pane zoom in app.tsx, which
        // takes either), never a scroll.
        if (e.ctrlKey || e.metaKey) return;
        if (opts.keepWheel && keepInPanel(e)) return;
        // deltaY 0 is a horizontal scroll inside the box.
        if (e.deltaY === 0) return;
        const pane = paneOf();
        if (!pane) return;
        watchPane(pane);
        const dir = e.deltaY < 0 ? -1 : 1;
        // The panel's own readings of "overflows" and "at its edge" (panel-wheel.ts), slack included.
        const overflows = hasRoom(el, "y");
        const atEdge = !canMove(el, "y", dir);
        const prev = skids.get(pane) ?? SKID_IDLE;
        // The setting is read when a gesture begins and holds for it: the wheel comes over this box, or it turns
        // again after the pause that ends a gesture. A change applies to panes already open, from the next gesture.
        if (limit === undefined || prev.box !== el || e.timeStamp - prev.lastAt >= SKID_GESTURE_IDLE_MS) {
            limit = resolveSkidNotches(getSettingsKeyAtom(SKID_NOTCHES_SETTING)());
        }
        const { state, action } = nextSkid(prev, {
            box: el,
            dir,
            deltaY: e.deltaY,
            scrollTop: el.scrollTop,
            atEdge,
            limit,
            notches: wheelNotches(e),
            timeStamp: e.timeStamp,
            gestureStart: !opts.pane,
        });
        skids.set(pane, state);
        recordHandoff(e, action.kind);
        if (action.kind === "absorb") {
            // `contain` keeps an overflowing box's edge from relaying, so nothing
            // moves. A box that fits now (its content shrank after the wheel
            // scrolled it) has nothing for `contain` to act on, so cancel the
            // event there rather than trust the browser not to chain.
            if (!overflows) e.preventDefault();
            flash(dir);
        } else if (action.kind === "forward") {
            if (action.absorbed) flash(dir);
            e.preventDefault();
            if (!pane.contains(el)) relayGesture(pane, e, action.deltaY);
            scrollTranscriptBy(pane, action.deltaY);
        }
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => {
        el.removeEventListener("wheel", onWheel);
        clearTimeout(flashTimer);
        boxes.delete(el);
        el.classList.remove("scroll-handoff-box", "scroll-handoff-skid--top", "scroll-handoff-skid--bottom");
    };
}
