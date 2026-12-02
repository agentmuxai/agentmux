// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pane bodies of a window tab's first display come in turns.
 *
 * A window tab that is shown for the first time has all its panes' bodies to lay out and paint, and the whole switch
 * waited for them (a cold switch took 1 to 2 s, nearly all of it forced style and layout). Now the tab shows its pane
 * shells in the first frame after it is displayed (each pane's frame, its header and its loading cover), the reveal
 * gate lifts at once (tab-reveal.ts `liftRevealGateForShells`), and the bodies follow: the focused pane's in the next
 * frame, then one pane per frame. A body that is not yet its turn skips rendering (`content-visibility: hidden` on
 * `.block-content`, block.scss), so its layout cost lands in its own frame and the cover stays over it until it has
 * painted (block.tsx).
 *
 * Only a tab whose panes mounted while it was hidden is affected: a tab shown from its first moment (the first tab, a
 * new tab) and any pane added to a tab already shown mount as before.
 */
import { createEffect, createSignal, onCleanup, type Accessor } from "solid-js";
import { liftRevealGateForShells } from "@/app/store/tab-reveal";

/** The longest the bodies of one tab wait for their turns: past it every body opens at once. */
export const TURN_CAP_MS = 3000;

interface Entry {
    focused: () => boolean;
    open: () => void;
}

interface TabTurns {
    /** idle: not displayed yet; running: its turns are being given; done: every later pane mounts open. */
    phase: "idle" | "running" | "done";
    entries: Set<Entry>;
}

const tabs = new Map<string, TabTurns>();
const shellsAt = new Map<string, number>();

/** Timing primitives, injectable for the tests. */
export interface TurnDeps {
    frame: (cb: () => void) => void;
    now: () => number;
    later: (cb: () => void, ms: number) => () => void;
    log: (line: string) => void;
}

const realDeps: TurnDeps = {
    frame: (cb) => {
        requestAnimationFrame(cb);
    },
    now: () => performance.now(),
    later: (cb, ms) => {
        const id = setTimeout(cb, ms);
        return () => clearTimeout(id);
    },
    log: (line) => console.info(line),
};

let deps: TurnDeps = realDeps;

/** For the tests: other timing primitives, and no state left from another test. */
export function __setTurnDepsForTests(next: Partial<TurnDeps> | null): void {
    deps = next ? { ...realDeps, ...next } : realDeps;
    tabs.clear();
    shellsAt.clear();
}

/** When (`performance.now()`) the shells of `tabId` were handed to the frame, or null: it had no turns to give. */
export function shellsHandedToFrameAt(tabId: string): number | null {
    return shellsAt.get(tabId) ?? null;
}

/** The tab is gone: forget what it was given. */
export function forgetTabTurns(tabId: string): void {
    tabs.delete(tabId);
    shellsAt.delete(tabId);
}

function tabOf(tabId: string): TabTurns {
    let t = tabs.get(tabId);
    if (t == null) {
        t = { phase: "idle", entries: new Set() };
        tabs.set(tabId, t);
    }
    return t;
}

function begin(tabId: string, t: TabTurns): void {
    t.phase = "running";
    const startedAt = deps.now();
    const waiting = [...t.entries];
    const panes = waiting.length;
    let cancelCap = () => {};
    let finished = false;
    const finish = (how: string) => {
        if (finished) return;
        finished = true;
        cancelCap();
        t.phase = "done";
        deps.log(`[perf] tab-switch-turns to=${tabId} panes=${panes} ${how} total=${Math.round(deps.now() - startedAt)}ms`);
    };
    cancelCap = deps.later(() => {
        for (const e of t.entries) e.open();
        t.entries.clear();
        finish("capped=true");
    }, TURN_CAP_MS);
    // The frame after the display flip renders the shells (bodies skip rendering): the gate lifts in it, and the first
    // body waits for the frame after, so the shells are on screen before any body costs a frame.
    deps.frame(() => {
        shellsAt.set(tabId, deps.now());
        liftRevealGateForShells(tabId);
        const queue = waiting.sort((a, b) => Number(b.focused()) - Number(a.focused()));
        const next = () => {
            const e = queue.shift();
            if (e == null) return finish("capped=false");
            if (t.entries.delete(e)) e.open();
            if (queue.length === 0) return finish("capped=false");
            deps.frame(next);
        };
        if (queue.length === 0) return finish("capped=false");
        deps.frame(next);
    });
}

/**
 * Whether this pane's body may render now. True at once for a pane that mounts in a tab already displayed (or already
 * given its turns); false for one that mounts in a hidden tab, until the tab is displayed and its turn comes.
 */
export function useBodyTurn(tabId: string | null, displayed: Accessor<boolean>, focused: () => boolean): Accessor<boolean> {
    if (tabId == null) return () => true;
    const t = tabOf(tabId);
    if (t.phase === "idle" && displayed()) t.phase = "done";
    const [open, setOpen] = createSignal(t.phase !== "idle");
    if (open()) return open;
    const entry: Entry = { focused, open: () => setOpen(true) };
    t.entries.add(entry);
    onCleanup(() => t.entries.delete(entry));
    createEffect(() => {
        if (displayed() && t.phase === "idle") begin(tabId, t);
    });
    return open;
}
