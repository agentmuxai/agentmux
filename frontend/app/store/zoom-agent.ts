// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An agent reading and setting zoom, as the page does it (MuxAPI `Zoom`, docs/specs/SPEC_MUXAPI_ZOOM_2026_11_24.md):
// srv decides who may touch which pane (the caller's own tab) and sends the proven agent name; this applies the value
// the way the person's own zoom does, tells the person with an Undo, and never moves focus. Published to the host as
// `window.__agentmux_zoom`, which it calls in the window that holds the caller's pane.

import { t } from "@/app/i18n/i18n";
import { setNotificationAction } from "@/app/notification/usenotification";
import { getBlockComponentModel } from "@/app/store/block-component-registry";
import { notifications, pushNotification } from "@/app/store/flash-notifications";
import { markNotificationRead, recordNotification } from "@/app/notification/notification-history";
import { listPaneTabs, paneTabCapability, paneTabLabelFor } from "@/app/store/pane-tab-registry";
import { operatorPromptOpen } from "@/app/store/keymodel-dispatch";
import { chromeZoomAtom } from "./chrome-zoom";
import { getBlockZoom, setChromeZoomTo, zoomBlockTo } from "./zoom";
import {
    checkValue,
    mergeChanges,
    noticeOf,
    planUndo,
    rangeOf,
    refusal,
    undoable,
    UNDO_MS,
    UndoLedger,
    type ZoomChange,
    type ZoomRange,
    type ZoomRefusal,
    type ZoomTarget,
} from "./zoom-agent-core";
import { DEFAULT_ZOOM, MIN_ZOOM, zoomMaxOf } from "./zoom-factor";
import { DEFAULT_MIN_TEXT_PX, fitsMeasure, floorToHundredth, overflowFree, searchFit, type Measure } from "./zoom-fit-core";
import { FIT_IGNORE_VIEWS, measurePane } from "./zoom-fit-dom";
import { holdPaneZoom, settlePaneZoom } from "./pane-zoom-local";
import { splitSubject, zoomSubjectsOf } from "./zoom-parts";

const ledger = new UndoLedger();

/** `block` is a pane's id, or a subject (a part of a pane, zoom-parts.ts). */
const viewOf = (block: string): string | undefined => getBlockComponentModel(splitSubject(block).blockId)?.viewModel?.viewType;
const supported = (block: string): boolean => !!paneTabCapability(viewOf(block), "paneZoom");
const nameOf = (block: string): string => paneTabLabelFor(viewOf(block));

/** The views whose panes take part in pane zoom, for a refusal that says what works. */
const zoomableViews = (): string[] => listPaneTabs().filter((m) => m.capabilities?.paneZoom).map((m) => m.view).sort();

const chromeRange = (): ZoomRange => rangeOf("chrome");
const paneRange = (block: string): ZoomRange => rangeOf("pane", zoomMaxOf(block));

/** The value of `c`'s target now, for what Undo may put back; none when the pane is gone. */
function currentOf(c: ZoomChange): number | undefined {
    if (c.target === "chrome") return chromeZoomAtom();
    return c.block ? (getBlockZoom(c.block) ?? undefined) : undefined;
}

function writeValue(target: ZoomTarget, block: string | undefined, value: number): void {
    if (target === "chrome") setChromeZoomTo(value);
    else if (block) zoomBlockTo(block, value);
}

/** Why a write to `target` is held back: something is waiting on the person (an approval, a grant, a question). */
function promptRefusal(block?: string): ZoomRefusal | null {
    return operatorPromptOpen(block ?? null)
        ? refusal("person_prompt_showing", "an approval, grant or question for the person is open here: try again when they have answered it", { kind: "approval" })
        : null;
}

function paneProblem(block: string): ZoomRefusal | null {
    if (!getBlockComponentModel(block)) return refusal("not_found", `${block} is not a pane in this window`);
    if (!supported(block)) {
        return refusal("unsupported_view", `${nameOf(block)} panes have no pane zoom`, { view: viewOf(block), views: zoomableViews(), note: "a browser pane takes Browser with action zoom" });
    }
    return null;
}

/** What each agent's notice shows and its Undo puts back, and the history rows of those changes. */
const shown = new Map<string, { changes: ZoomChange[]; rows: string[] }>();
let rowCount = 0;

/** The notice, with Undo: who changed what. The agent's name is the proven one srv sent. */
function announce(agent: string, changes: ZoomChange[]): void {
    const id = `zoom-agent:${agent}`;
    const at = Date.now();
    // A notice still up takes the new changes in: one Undo, back to before the first of them.
    const up = notifications().some((n) => n.id === id) ? shown.get(agent) : undefined;
    const all = up ? mergeChanges(up.changes, changes) : changes;
    const note = { icon: "fa-magnifying-glass", timestamp: new Date().toISOString(), type: "info" as const };
    // Each call keeps its own history row: the notice replaces itself, and its row would be replaced with it.
    const row = { id: `${id}:${at}:${rowCount++}`, ...note, ...noticeOf(agent, changes, nameOf) };
    recordNotification(row, at);
    const rows = [...(up?.rows ?? []), row.id];
    shown.set(agent, { changes: all, rows });
    setNotificationAction(`${id}:undo`, () => {
        if (!undoable(at, Date.now())) return;
        shown.delete(agent);
        for (const rowId of rows) markNotificationRead({ id: rowId });
        undoNow(agent, all);
    });
    pushNotification({
        id,
        ...note,
        ...noticeOf(agent, all, nameOf),
        history: false,
        expiration: at + UNDO_MS,
        expiresWithActions: true,
        actions: [{ label: t("filesFooter.undo"), actionKey: `${id}:undo` }],
    });
}

/** Puts back every change the person has not touched since; the rest are named. */
function undoNow(agent: string, changes: ZoomChange[], inScope?: (c: ZoomChange) => boolean): { restored: ZoomChange[]; left: { target: ZoomTarget; block?: string; reason: string }[] } {
    const { restore, left } = planUndo(changes, currentOf, inScope);
    for (const c of restore) writeValue(c.target, c.block, c.before);
    if (left.length > 0 && restore.length === 0) {
        pushNotification({
            id: `zoom-agent:${agent}:undone`,
            icon: "fa-magnifying-glass",
            title: t("shortcutNotice.notUndone"),
            message: t("zoomNotice.changedSince"),
            timestamp: new Date().toISOString(),
            type: "info",
            expiration: Date.now() + 8000,
            history: false,
        });
    }
    return { restored: restore, left };
}

/** The answer for changes made: the token, and the notice shown. */
function made(agent: string, changes: ZoomChange[]): Record<string, unknown> {
    const real = changes.filter((c) => Math.abs(c.after - c.before) >= 0.005);
    if (real.length === 0) return { ok: true, changes, unchanged: true };
    announce(agent, real);
    return { ok: true, changes: real, undo_token: ledger.add(agent, real), shown: true };
}

type GetReq = { blocks: string[] };
type SetReq = { agent: string; target: ZoomTarget; block?: string; value: unknown };
type ResetReq = { agent: string; target: ZoomTarget | "all"; block?: string; blocks?: string[]; chrome?: boolean };
type UndoReq = { agent: string; token: unknown; panes?: string[] };

/** `get`: the chrome's zoom and each named pane's, with their ranges. */
function zoomGet(req: GetReq): Record<string, unknown> {
    const panes = req.blocks.map((block) => {
        const view = viewOf(block);
        const ok = supported(block);
        const value = ok ? getBlockZoom(block) : null;
        return {
            block,
            view,
            title: nameOf(block),
            supported: ok,
            ...(value == null ? {} : { zoom: { value, ...paneRange(block), mechanism: "css" } }),
        };
    });
    return { ok: true, window: { chrome: { value: chromeZoomAtom(), ...chromeRange() } }, panes };
}

/** `set`: a pane's zoom, or the window's chrome, by value. */
export function zoomSet(req: SetReq): Record<string, unknown> {
    const range = req.target === "chrome" ? chromeRange() : req.block ? paneRange(req.block) : null;
    if (!range) return refusal("not_found", "set with target pane needs `block`");
    const problem = req.target === "pane" && req.block ? paneProblem(req.block) : null;
    if (problem) return problem;
    const value = checkValue(req.value, range);
    if (typeof value !== "number") return value;
    const held = promptRefusal(req.target === "pane" ? req.block : undefined);
    if (held) return held;
    const before = req.target === "chrome" ? chromeZoomAtom() : (getBlockZoom(req.block ?? "") ?? DEFAULT_ZOOM);
    writeValue(req.target, req.block, value);
    return { target: req.target, ...(req.block ? { block: req.block } : {}), before, after: value, ...made(req.agent, [{ target: req.target, block: req.block, before, after: value }]) };
}

/** `reset`: back to 100%. `all` is every zoomable pane in the tab (`blocks`), and the chrome too with `chrome`. */
function zoomReset(req: ResetReq): Record<string, unknown> {
    // A pane's independent parts (the Editor's file tree, the Files places) are levels of their own: reset with it.
    const named = req.target === "all" ? (req.blocks ?? []).filter(supported) : req.target === "pane" && req.block ? [req.block] : [];
    const panes = named.flatMap(zoomSubjectsOf);
    for (const b of named) {
        const problem = req.target === "pane" ? paneProblem(b) : null;
        if (problem) return problem;
    }
    const wantChrome = req.target === "chrome" || (req.target === "all" && req.chrome === true);
    if (panes.length === 0 && !wantChrome) return refusal("not_found", "reset needs target pane with `block`, target chrome, or target all");
    const held = promptRefusal(req.target === "pane" ? req.block : undefined);
    if (held) return held;
    const changes: ZoomChange[] = panes.map((block) => ({ target: "pane", block, before: getBlockZoom(block) ?? DEFAULT_ZOOM, after: DEFAULT_ZOOM }));
    if (wantChrome) changes.push({ target: "chrome", before: chromeZoomAtom(), after: DEFAULT_ZOOM });
    for (const c of changes) if (Math.abs(c.after - c.before) >= 0.005) writeValue(c.target, c.block, DEFAULT_ZOOM);
    return made(req.agent, changes);
}

/** `prompt`: whether a write to `block` is held back for the person. srv asks before it zooms a browser pane, which this window does not zoom itself. */
export function zoomPrompt(req: { block?: string }): Record<string, unknown> {
    return promptRefusal(req.block) ?? { ok: true };
}

/** `undo`: what a token's call changed, except what the person has changed since. */
function zoomUndo(req: UndoReq): Record<string, unknown> {
    const changes = ledger.take(req.agent, req.token);
    if (!Array.isArray(changes)) return changes;
    const scope = req.panes ? new Set(req.panes) : null;
    return { ok: true, ...undoNow(req.agent, changes, scope ? (c) => c.target === "chrome" || scope.has(splitSubject(c.block ?? "").blockId) : undefined) };
}

/** `all`: the panes are the whole tab (none was named), so a pane with no pane zoom is listed apart, not counted against `ok`. */
type CheckReq = { blocks: string[]; axis?: "x" | "y" | "both"; minTextPx?: number; all?: boolean };
type FitReq = { agent: string; blocks: string[]; max?: number; minTextPx?: number; axis?: "x" | "y" | "both"; apply?: boolean; all?: boolean };

/** The panes a whole-tab call looks at, and the ones with no pane zoom (a browser, a widget) that it leaves out. A named pane is never left out. */
function zoomablePanes(req: { blocks: string[]; all?: boolean }): { blocks: string[]; not_zoomable: { block: string; view?: string }[] } {
    const out = (b: string): boolean => !!req.all && !!getBlockComponentModel(splitSubject(b).blockId) && !supported(b);
    return { blocks: req.blocks.filter((b) => !out(b)), not_zoomable: req.blocks.filter(out).map((block) => ({ block, view: viewOf(block) })) };
}

/** `CSS.escape`, which a test DOM may not have. */
const cssString = (v: string): string => (globalThis.CSS?.escape ? CSS.escape(v) : v.replace(/["\\]/g, "\\$&"));

/** The pane's body as laid out, or why it can't be measured (a hidden tab, a minimized pane). */
function bodyOf(block: string): Element | ZoomRefusal {
    const el = document.querySelector(`[data-blockid="${cssString(block)}"]:not(.block-preview) .block-content`);
    if (!el) return refusal("tab_not_visible", "the pane is not laid out: its tab is not showing. Bring the tab forward (that is the person's to do); this tool never does");
    const r = el.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) return refusal("pane_minimized", "the pane has no size on screen (minimized or hidden): restore it, then try again");
    return el;
}

const measureOpts = (block: string, axis: "x" | "y" | "both" | undefined, minTextPx: number | undefined) => ({
    axis: axis ?? "x",
    minTextPx: minTextPx ?? DEFAULT_MIN_TEXT_PX,
    view: viewOf(block),
});

/** `check`: what is cut off or out of view in each pane, at the zoom it shows now. Changes nothing. */
export function zoomCheck(req: CheckReq): Record<string, unknown> {
    const { blocks, not_zoomable } = zoomablePanes(req);
    const panes = blocks.map((block) => {
        const problem = paneProblem(block);
        if (problem) return { block, view: viewOf(block), fits: false, ...problem };
        const body = bodyOf(block);
        if (!(body instanceof Element)) return { block, view: viewOf(block), fits: false, ...body };
        const zoom = getBlockZoom(block) ?? DEFAULT_ZOOM;
        if (FIT_IGNORE_VIEWS.has(viewOf(block) ?? "")) return { block, view: viewOf(block), zoom, chrome: chromeZoomAtom(), fits: true, reflows: true, clipped: [], out_of_view: [] };
        const m = measurePane(body, measureOpts(block, req.axis, req.minTextPx));
        return { block, view: viewOf(block), zoom, chrome: chromeZoomAtom(), fits: fitsMeasure(m), ...m };
    });
    return { ok: panes.every((p) => p.fits === true), panes, ...(not_zoomable.length > 0 ? { not_zoomable } : {}) };
}

/** One pane fitted: the largest zoom at which it is clean, measured without a paint, then applied unless `apply` is false. */
function fitOne(block: string, req: FitReq, changes: ZoomChange[]): Record<string, unknown> {
    const body = bodyOf(block);
    if (!(body instanceof Element)) return { block, applied: false, ...body };
    const before = getBlockZoom(block) ?? DEFAULT_ZOOM;
    const view = viewOf(block);
    if (FIT_IGNORE_VIEWS.has(view ?? "")) return { block, view, before, after: before, fits: true, applied: false, reflows: true };
    const opts = measureOpts(block, req.axis, req.minTextPx);
    const top = zoomMaxOf(block);
    // Down to a hundredth, never up: a pane at 0.835 is searched from 0.83, so fit never makes a pane larger than it was or than `max`.
    const ceiling = floorToHundredth(Math.min(req.max ?? before, top));
    // Every level tried is shown and read in this one task, so the browser paints none of them.
    let seq = 0;
    const measureAt = (z: number): Measure => {
        seq = holdPaneZoom(block, z);
        return measurePane(body, opts);
    };
    // The search is on overflow alone (monotone in the zoom); the text floor is read at the zoom it finds.
    const found = searchFit({ ceiling, floor: MIN_ZOOM, clean: (z) => overflowFree(measureAt(z)) });
    const at = found.value ?? MIN_ZOOM;
    const m = measureAt(at);
    settlePaneZoom(block, seq, true);
    if (found.value === null) {
        const limiting = m.clipped[0] ?? m.out_of_view[0];
        return { block, view, before, error: "too_narrow", floor: MIN_ZOOM, limiting, message: `even at ${MIN_ZOOM * 100}% something is cut off: the pane is too narrow for its content` };
    }
    if (m.smallest_text?.below_floor) {
        // Any zoom with room for the content is smaller than this one, so its text is smaller still.
        return { block, view, before, error: "text_too_small", at: found.value, smallest_text: m.smallest_text, message: `the content fits only at ${Math.round(found.value * 100)}%, where its smallest text is ${m.smallest_text.effective_px}px, under ${req.minTextPx ?? DEFAULT_MIN_TEXT_PX}px: lower min_text_px, or give the pane more room` };
    }
    const apply = req.apply !== false;
    if (apply && Math.abs(found.value - before) >= 0.005) {
        writeValue("pane", block, found.value);
        changes.push({ target: "pane", block, before, after: found.value });
    }
    return { block, view, before, after: found.value, fits: true, applied: apply && Math.abs(found.value - before) >= 0.005, ...(m.smallest_text ? { smallest_text: m.smallest_text } : {}), measures: found.measures };
}

/** `fit`: each pane's zoom set to the largest value at which its content is not cut off; one notice and one undo token for the call. */
export function zoomFit(req: FitReq): Record<string, unknown> {
    const { blocks, not_zoomable } = zoomablePanes(req);
    const named = blocks.filter((b) => !paneProblem(b));
    const skipped = blocks.filter((b) => paneProblem(b)).map((b) => ({ block: b, ...paneProblem(b) }));
    const apply = req.apply !== false;
    const refuse = apply ? promptRefusal() : null;
    if (refuse) return refuse;
    const changes: ZoomChange[] = [];
    const results = named.map((block) => fitOne(block, req, changes));
    const refused = [...skipped, ...results.filter((r) => typeof r.error === "string")];
    const done = results.filter((r) => typeof r.error !== "string");
    const out: Record<string, unknown> = { ok: refused.length === 0, results: done, refused, ...(not_zoomable.length > 0 ? { not_zoomable } : {}) };
    // `out` last: the notice and undo token are added, and `ok` stays false when a pane was refused.
    return changes.length > 0 ? { ...made(req.agent, changes), ...out } : out;
}

/** Publishes the API to the host as `window.__agentmux_zoom` (crates/cef `browser_api/zoom_bridge.rs` calls it). */
export function installZoomApi(): void {
    (window as unknown as { __agentmux_zoom: unknown }).__agentmux_zoom = { get: zoomGet, set: zoomSet, reset: zoomReset, undo: zoomUndo, check: zoomCheck, fit: zoomFit, prompt: zoomPrompt };
}
