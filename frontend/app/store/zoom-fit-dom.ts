// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What is cut off in a laid-out pane (docs/specs/SPEC_MUXAPI_ZOOM_2026_11_24.md §5, §6). One function, `measurePane`,
// reads the pane's body as the page shows it: `Zoom check` reports it and `Zoom fit` searches with it, so a pane that fit
// calls clean is clean for check. It reads the layout and changes nothing.

import { effectivePx, labelOf, type Clipped, type Measure, type OutOfView, type SmallestText } from "./zoom-fit-core";

/** More than this much hidden counts, so sub-pixel rounding does not. */
const SLACK_PX = 1;

/** Views whose content scrolls or reflows by design (a terminal's columns follow the width, a transcript and an editor scroll): they fit at any zoom. */
export const FIT_IGNORE_VIEWS: ReadonlySet<string> = new Set(["term", "agent", "editor", "browser", "log", "vault"]);

/** Elements whose text is never read for a label: a secret field, a masked value, a prompt for the person. */
const SECRET = "input[type=password], [data-redact], [data-secret], [data-operator-only]";
const IGNORED = "[data-fit-ignore], [aria-hidden=true]";

export type MeasureOpts = { axis: "x" | "y" | "both"; minTextPx: number; view?: string };

const style = (el: Element): CSSStyleDeclaration => getComputedStyle(el);
/** Whether `el` is in something marked to be skipped, inside `root`. */
const ignored = (el: Element, root: Element): boolean => {
    const mark = el.closest(IGNORED);
    return !!mark && root.contains(mark);
};
const secret = (el: Element): boolean => !!el.closest(SECRET);
const scrolls = (overflow: string): boolean => overflow === "auto" || overflow === "scroll";

/** The text `el` shows, without the text of a secret or ignored element inside it: a label never carries a masked value. */
function textOf(el: Element): string {
    if (secret(el)) return "";
    let out = "";
    for (const n of Array.from(el.childNodes)) {
        if (n.nodeType === 3) out += n.textContent ?? "";
        else if (n.nodeType === 1 && !(n as Element).matches(`${SECRET}, ${IGNORED}`)) out += ` ${textOf(n as Element)} `;
    }
    return out;
}

const label = (el: Element, view?: string): string =>
    secret(el) ? "hidden field" : labelOf({ ariaLabel: el.getAttribute("aria-label"), text: textOf(el), tag: el.tagName, view });

/** Whether `el` has a text of its own (a text node child), so a wrapper is not read as text. */
const hasOwnText = (el: Element): boolean => Array.from(el.childNodes).some((n) => n.nodeType === 3 && (n.textContent ?? "").trim() !== "");

/** The sideways and, when asked, vertical overflow of the scrollers in `root`, as the children or the scroller itself that are out of view. */
function outOfView(root: Element, opts: MeasureOpts): OutOfView[] {
    const found: OutOfView[] = [];
    for (const el of root.querySelectorAll("*")) {
        if (ignored(el, root)) continue;
        const cs = style(el);
        for (const axis of ["x", "y"] as const) {
            if (!(opts.axis === "both" || opts.axis === axis)) continue;
            if (!scrolls(axis === "x" ? cs.overflowX : cs.overflowY)) continue;
            const hidden = axis === "x" ? el.scrollWidth - el.clientWidth : el.scrollHeight - el.clientHeight;
            if (hidden <= SLACK_PX) continue;
            const box = el.getBoundingClientRect();
            const edge = (r: DOMRect): [number, number] => (axis === "x" ? [r.left, r.right] : [r.top, r.bottom]);
            const [lo, hi] = edge(box);
            const size = hi - lo || 1;
            const out = Array.from(el.children).filter((c) => !ignored(c, root)).map((c) => ({ c, r: c.getBoundingClientRect() })).filter(({ r }) => {
                const [a, b] = edge(r);
                return b > hi + SLACK_PX || a < lo - SLACK_PX;
            });
            const kind = axis === "x" ? "column" : "row";
            if (out.length === 0) {
                found.push({ label: label(el, opts.view), kind, axis, hidden_px: Math.round(hidden), hidden_fraction: Math.round((hidden / (size + hidden)) * 100) / 100 });
                continue;
            }
            for (const { c, r } of out) {
                const [a, b] = edge(r);
                const px = Math.max(b - hi, lo - a, 0);
                const own = (b - a) || 1;
                found.push({ label: label(c, opts.view), kind, axis, hidden_px: Math.round(px), hidden_fraction: Math.round(Math.min(1, px / own) * 100) / 100 });
            }
        }
    }
    return found;
}

/** Whether `el` shows text, its own or a descendant's (a wrapper that clips chips has none of its own), without a secret's. */
const showsText = (el: Element): boolean => hasOwnText(el) || textOf(el).trim() !== "";

/**
 * Text the viewer can read only in part: an ellipsis or a hidden overflow that cuts it. Sideways for axis x, vertically (a
 * line clamp, a fixed height) for axis y, both for both. The element may hold its text in children, as a clipping row does.
 */
function clipped(root: Element, opts: MeasureOpts): Clipped[] {
    const found: Clipped[] = [];
    for (const el of root.querySelectorAll("*")) {
        if (ignored(el, root) || !showsText(el)) continue;
        const cs = style(el);
        if (opts.axis !== "y") {
            const ellipsis = cs.textOverflow === "ellipsis";
            if ((ellipsis || cs.overflowX === "hidden") && el.scrollWidth - el.clientWidth > SLACK_PX) {
                found.push({ label: label(el, opts.view), kind: ellipsis ? "ellipsis" : "clipped", visible_px: Math.round(el.clientWidth), needed_px: Math.round(el.scrollWidth) });
            }
        }
        if (opts.axis !== "x" && cs.overflowY === "hidden" && el.scrollHeight - el.clientHeight > SLACK_PX) {
            found.push({ label: label(el, opts.view), kind: "clipped", axis: "y", visible_px: Math.round(el.clientHeight), needed_px: Math.round(el.scrollHeight) });
        }
    }
    return found;
}

/** The smallest text on screen, as the viewer sees it, and whether it is below the floor. */
function smallest(root: Element, opts: MeasureOpts): SmallestText | undefined {
    let least: SmallestText | undefined;
    for (const el of root.querySelectorAll("*")) {
        if (ignored(el, root) || secret(el) || !hasOwnText(el)) continue;
        const css = parseFloat(style(el).fontSize);
        if (!(css > 0)) continue;
        const e = effectivePx(css, el.getBoundingClientRect().width, (el as HTMLElement).offsetWidth ?? 0);
        if (!least || e < least.effective_px) least = { label: label(el, opts.view), css_px: css, effective_px: e, below_floor: e < opts.minTextPx };
    }
    return least;
}

/** What is cut off in `root`, at the zoom it shows now. */
export function measurePane(root: Element, opts: MeasureOpts): Measure {
    const m: Measure = { clipped: clipped(root, opts), out_of_view: outOfView(root, opts) };
    const least = smallest(root, opts);
    if (least) m.smallest_text = least;
    return m;
}
