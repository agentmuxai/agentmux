// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The rules of an agent's zoom change (MuxAPI `Zoom`, docs/specs/SPEC_MUXAPI_ZOOM_2026_11_24.md §4.3, §7): what a
// value may be, the undo tokens an agent is given, and what Undo may put back. Pure, so the rules are tested without a
// window; zoom-agent.ts applies them to the page.

import { t } from "@/app/i18n/i18n";
import { DEFAULT_ZOOM, MAX_ZOOM, MIN_ZOOM } from "./zoom-factor";

/** How long a change can be undone, as long as the person's notice shows it. */
export const UNDO_MS = 60_000;

/** The step the person's keys and wheel take, told to the agent for information. */
const PANE_STEP = 0.1;
const CHROME_STEP = 0.05;

export type ZoomTarget = "pane" | "chrome";

/** One value a call changed: `block` for a pane, none for the window's chrome. */
export type ZoomChange = { target: ZoomTarget; block?: string; before: number; after: number };

/** A refused call: `error` is the code the spec lists (section 10), `message` says what works instead. */
export type ZoomRefusal = { ok: false; error: string; message: string } & Record<string, unknown>;

export const refusal = (error: string, message: string, extra: Record<string, unknown> = {}): ZoomRefusal => ({ ok: false, error, message, ...extra });

/** A zoom as the store keeps it: rounded to 0.01. */
const roundZoom = (v: number): number => Math.round(v * 100) / 100;

/** The range an agent's value must be inside; a PDF pane's top is its own. */
export type ZoomRange = { min: number; max: number; step: number; default: number };

export const rangeOf = (target: ZoomTarget, max: number = MAX_ZOOM): ZoomRange => ({
    min: MIN_ZOOM,
    max,
    step: target === "chrome" ? CHROME_STEP : PANE_STEP,
    default: DEFAULT_ZOOM,
});

/**
 * `value` as a stored zoom, or the refusal. A value out of range is refused, not clamped (a script must not believe it
 * set 0.3 when it got 0.5); the range is checked on the value as given, then it is rounded like the person's write.
 */
export function checkValue(value: unknown, range: ZoomRange): number | ZoomRefusal {
    if (typeof value !== "number" || !Number.isFinite(value)) {
        return refusal("out_of_range", "value is a zoom factor, a number: 1.0 is 100%", { min: range.min, max: range.max });
    }
    if (value < range.min - 1e-9 || value > range.max + 1e-9) {
        return refusal("out_of_range", `${value} is outside ${range.min} to ${range.max}`, { min: range.min, max: range.max });
    }
    return roundZoom(value);
}

type Entry = { agent: string; at: number; changes: ZoomChange[] };

/**
 * The undo tokens: random, single use, kept for `UNDO_MS`, and only for the agent the change was made for (the proven
 * name srv sends, never a name in the request). Any other caller, a used token and an unknown one are all `not_found`.
 */
export class UndoLedger {
    private entries = new Map<string, Entry>();

    constructor(
        private now: () => number = Date.now,
        private newToken: () => string = defaultToken
    ) {}

    add(agent: string, changes: ZoomChange[]): string {
        this.sweep();
        const token = this.newToken();
        this.entries.set(token, { agent, at: this.now(), changes });
        return token;
    }

    take(agent: string, token: unknown): ZoomChange[] | ZoomRefusal {
        const entry = typeof token === "string" ? this.entries.get(token) : undefined;
        if (!entry || entry.agent !== agent) return refusal("not_found", "no such undo token for you: it was used, or it is not yours");
        this.entries.delete(token as string);
        if (this.now() - entry.at > UNDO_MS) return refusal("undo_expired", "the undo window has passed (60 seconds); set the value again");
        return entry.changes;
    }

    private sweep(): void {
        const cutoff = this.now() - UNDO_MS;
        for (const [token, e] of this.entries) if (e.at < cutoff) this.entries.delete(token);
    }
}

function defaultToken(): string {
    const bytes = crypto.getRandomValues(new Uint8Array(12));
    return `zoom-${Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

/** Whether a notice or token made at `at` can still be undone at `now`. */
export const undoable = (at: number, now: number): boolean => now - at <= UNDO_MS;

/**
 * What Undo does with `changes` given each target's value now: put back those the person has not touched since. An agent's
 * undo passes `inScope`, so a pane that has left the caller's tab since is left where it is; the person's own Undo does not.
 */
export function planUndo(
    changes: ZoomChange[],
    current: (c: ZoomChange) => number | undefined,
    inScope: (c: ZoomChange) => boolean = () => true
): { restore: ZoomChange[]; left: { target: ZoomTarget; block?: string; reason: string }[] } {
    const restore: ZoomChange[] = [];
    const left: { target: ZoomTarget; block?: string; reason: string }[] = [];
    for (const c of changes) {
        if (!inScope(c)) {
            left.push({ target: c.target, ...(c.block ? { block: c.block } : {}), reason: "not_in_your_tab" });
            continue;
        }
        const now = current(c);
        if (now !== undefined && Math.abs(now - c.after) < 0.005) restore.push(c);
        else left.push({ target: c.target, ...(c.block ? { block: c.block } : {}), reason: "changed_since" });
    }
    return { restore, left };
}

/**
 * A later call's changes joined to the ones a notice still shows, so its Undo goes back to what each target was before
 * the first. A value the person set between the two calls is theirs: Undo goes back to that, not past it.
 */
export function mergeChanges(up: ZoomChange[], next: ZoomChange[]): ZoomChange[] {
    const out = [...up];
    for (const c of next) {
        const i = out.findIndex((o) => o.target === c.target && o.block === c.block);
        if (i < 0) out.push(c);
        else out[i] = Math.abs(out[i].after - c.before) < 0.005 ? { ...c, before: out[i].before } : c;
    }
    return out;
}

const pct = (v: number): string => `${Math.round(v * 100)}%`;

/** The notice the person reads: who changed what, from what to what. `name` says what a pane is called. */
export function noticeOf(agent: string, changes: ZoomChange[], name: (block: string) => string): { title: string; message: string } {
    const one = changes[0];
    if (changes.length === 1 && one) {
        const what = one.target === "chrome" ? t("zoomNotice.window") : t("zoomNotice.pane", { name: name(one.block ?? "") });
        return { title: t("zoomNotice.changedOne", { agent }), message: t("zoomNotice.set", { agent, what, before: pct(one.before), after: pct(one.after) }) };
    }
    return { title: t("zoomNotice.changed", { agent, count: changes.length }), message: t("zoomNotice.changedMany", { agent, count: changes.length }) };
}
