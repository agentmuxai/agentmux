// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One ResizeObserver for every member that joins, so that a round of resizes is handled in three passes, not as many
 * callbacks as there are members.
 *
 * Why: each member used to have an observer of its own whose callback read layout (a scroller's scrollHeight and
 * clientHeight, the animations of its panel), wrote (a scrollTop pin), and then told the page (a signal that flips a class).
 * The browser runs the callbacks of a round one after the other, so the next member's first read came after the last
 * member's page update and made the browser style and lay the page out on the spot: one forced pass per member per
 * frame. In a window with many streaming tool previews that was 4 to 6 passes of 90 to 290 ms in one frame (task #49438).
 *
 * Now a round is: every member `measure`s (reads only; the first read may pay for a pass that something else dirtied,
 * the rest find layout clean), then every member `apply`s (writes that leave layout alone, such as scrollTop), then every
 * member's `after` runs (what updates the page). A member whose reads need its own earlier writes does not belong here.
 *
 * Which members run: those with an observed element in the round's entries. Called with no entries (a test, a host
 * that does not pass them) every member runs. One member's failure does not stop the others: it is rethrown on its own.
 */

import { census } from "@/perf/census";

export interface ResizeMember<M> {
    /** Reads only. Whatever `apply` and `after` need from layout is returned here. */
    measure(): M;
    /** Writes that do not change layout (a scroll position). No layout reads. */
    apply?(measured: M): void;
    /** What updates the page (a signal, a class). No layout reads. */
    after?(measured: M): void;
}

export interface ResizeMembership {
    observe(el: Element, opts?: ResizeObserverOptions): void;
    unobserve(el: Element): void;
    /** Leave the batch: nothing of this member is observed or run again. */
    disconnect(): void;
}

interface Slot {
    member: ResizeMember<unknown>;
    els: Set<Element>;
}

interface Batch {
    /** The ResizeObserver class this batch was made from: a different one (a test's) starts a new batch. */
    ctor: typeof ResizeObserver;
    ro: ResizeObserver;
    slots: Set<Slot>;
    byEl: Map<Element, Slot>;
}

let batch: Batch | undefined;

function current(): Batch | undefined {
    const ctor = typeof ResizeObserver !== "undefined" ? ResizeObserver : undefined;
    if (!ctor) return undefined;
    if (batch?.ctor === ctor) return batch;
    const made: Batch = { ctor, ro: undefined as unknown as ResizeObserver, slots: new Set(), byEl: new Map() };
    made.ro = new ctor((entries?: ResizeObserverEntry[]) => run(made, entries));
    batch = made;
    return made;
}

/** One round: reads, then writes, then page updates. */
function run(b: Batch, entries: ResizeObserverEntry[] | undefined): void {
    let slots: Slot[];
    if (entries && entries.length > 0) {
        const hit = new Set<Slot>();
        for (const e of entries) {
            const slot = b.byEl.get(e.target);
            if (slot) hit.add(slot);
        }
        slots = [...hit];
    } else {
        slots = [...b.slots];
    }
    if (slots.length === 0) return;
    census()?.count("resize-batch", "rounds");
    census()?.count("resize-batch", "members", slots.length);
    const failed: unknown[] = [];
    const guard = (f: () => void): void => {
        try {
            f();
        } catch (e) {
            failed.push(e);
        }
    };
    const measured: { slot: Slot; m: unknown; ok: boolean }[] = slots.map((slot) => {
        let m: unknown;
        let ok = false;
        guard(() => {
            m = slot.member.measure();
            ok = true;
        });
        return { slot, m, ok };
    });
    for (const r of measured) if (r.ok && r.slot.member.apply) guard(() => r.slot.member.apply!(r.m));
    for (const r of measured) if (r.ok && r.slot.member.after) guard(() => r.slot.member.after!(r.m));
    // Each failure reaches the page's error reporting on its own, as it did from its own observer.
    for (const e of failed) queueMicrotask(() => {
        throw e;
    });
}

/**
 * Join the batch. Returns the member's handle, or undefined where there is no ResizeObserver (the caller keeps its own
 * fallback).
 */
export function joinResizeBatch<M>(member: ResizeMember<M>): ResizeMembership | undefined {
    const b = current();
    if (!b) return undefined;
    const slot: Slot = { member: member as ResizeMember<unknown>, els: new Set() };
    b.slots.add(slot);
    return {
        observe(el, opts) {
            slot.els.add(el);
            b.byEl.set(el, slot);
            b.ro.observe(el, opts);
        },
        unobserve(el) {
            slot.els.delete(el);
            if (b.byEl.get(el) === slot) b.byEl.delete(el);
            b.ro.unobserve(el);
        },
        disconnect() {
            for (const el of slot.els) {
                if (b.byEl.get(el) === slot) b.byEl.delete(el);
                b.ro.unobserve(el);
            }
            slot.els.clear();
            b.slots.delete(slot);
            // The last member leaving takes the observer with it: no idle observer, and the next join starts afresh.
            if (b.slots.size === 0) {
                b.ro.disconnect();
                if (batch === b) batch = undefined;
            }
        },
    };
}

/** For tests: forget the batch, so the next member starts a new one. */
export function resetResizeBatchForTests(): void {
    batch = undefined;
}
