// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The rules of fitting a pane to its content (docs/specs/SPEC_MUXAPI_ZOOM_2026_11_24.md §5, §6): the search over zoom
// levels, what a label is, and the verdict a measure gives. Pure: the DOM reads are in zoom-fit-dom.ts, which `fit` and
// `check` share, so a pane that fit calls clean is clean for check by construction.

/** The smallest effective text size, in CSS pixels, that `fit` may produce unless the call says otherwise. */
export const DEFAULT_MIN_TEXT_PX = 8;

/** `v` rounded down to a hundredth (a zoom is kept in hundredths), with a little slack so 0.83 is not read as 0.8299999. */
export const floorToHundredth = (v: number): number => Math.floor(v * 100 + 1e-6) / 100;

/** Text cut at its end: a label the viewer can read only in part. `axis` is "y" for text cut at the bottom (a line clamp); absent means sideways. */
export type Clipped = { label: string; kind: "ellipsis" | "clipped"; axis?: "y"; visible_px: number; needed_px: number };
/** A column, row or tab outside the visible box of its scroller. */
export type OutOfView = { label: string; kind: "column" | "row" | "tab"; axis: "x" | "y"; hidden_px: number; hidden_fraction: number };
export type SmallestText = { label: string; css_px: number; effective_px: number; below_floor: boolean };

/** What one measure of a pane found, at the zoom it was taken. */
export type Measure = { clipped: Clipped[]; out_of_view: OutOfView[]; smallest_text?: SmallestText };

/** Nothing is cut off or out of view. Less zoom only gives content more room, so this is what `searchFit` searches on. */
export const overflowFree = (m: Measure): boolean => m.clipped.length === 0 && m.out_of_view.length === 0;

/**
 * A pane fits when nothing is cut off or out of view and its smallest text is not below the floor. The text floor is not
 * part of the search: text only gets smaller as the zoom goes down, so it is read once, at the largest zoom with no overflow.
 */
export const fitsMeasure = (m: Measure): boolean => overflowFree(m) && !m.smallest_text?.below_floor;

const MAX_LABEL = 60;

/** The label of an element: its accessible name, else its visible text cut to 60 characters, else `<tag> in <view>`. */
export function labelOf(parts: { ariaLabel?: string | null; text?: string | null; tag: string; view?: string | null }): string {
    const name = parts.ariaLabel?.trim();
    if (name) return name.length > MAX_LABEL ? `${name.slice(0, MAX_LABEL - 1)}…` : name;
    const text = parts.text?.replace(/\s+/g, " ").trim();
    if (text) return text.length > MAX_LABEL ? `${text.slice(0, MAX_LABEL - 1)}…` : text;
    return `<${parts.tag.toLowerCase()}>${parts.view ? ` in ${parts.view}` : ""}`;
}

/** The size a text is drawn at: its computed `font-size` times the scale the laid-out box shows (zoom and chrome zoom). */
export const effectivePx = (cssPx: number, laidOutWidth: number, offsetWidth: number): number => {
    const scale = offsetWidth > 0 && laidOutWidth > 0 ? laidOutWidth / offsetWidth : 1;
    return Math.round(cssPx * scale * 100) / 100;
};

export type FitSearch = {
    /** The most the pane may be zoomed to: its zoom now, unless the call asked for more. */
    ceiling: number;
    /** The least: the target's own minimum. */
    floor: number;
    /** Whether the pane is clean at `z` (a value in hundredths). Each call is one measure. */
    clean: (z: number) => boolean;
};

const hundredths = (z: number): number => Math.round(z * 100);

/**
 * The largest zoom at which the pane is clean, or null when none down to the floor is. Less zoom gives content more
 * room, so cleanliness is nearly monotonic: binary search on whole hundredths, then a short climb to settle a pane whose
 * minimum width makes it not quite so. About six measures. `measures` counts them, for the answer and for tests.
 */
export function searchFit(s: FitSearch): { value: number | null; measures: number } {
    let measures = 0;
    const clean = (h: number): boolean => {
        measures++;
        return s.clean(h / 100);
    };
    const hi = hundredths(s.ceiling);
    const lo = hundredths(s.floor);
    if (hi < lo) return { value: null, measures };
    if (clean(hi)) return { value: hi / 100, measures };
    if (hi === lo || !clean(lo)) return { value: null, measures };
    let good = lo; // clean
    let bad = hi; // not clean
    while (bad - good > 1) {
        const mid = Math.floor((good + bad) / 2);
        if (clean(mid)) good = mid;
        else bad = mid;
    }
    // A pane whose minimum width breaks the monotone can be clean again just above the first level that was not.
    for (let probe = bad + 1; probe <= Math.min(hi - 1, bad + 2); probe++) if (clean(probe)) good = probe;
    return { value: good / 100, measures };
}
