// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An agent reading and setting zoom, as the page does it (MuxAPI `Zoom`, docs/specs/SPEC_MUXAPI_ZOOM_2026_11_24.md):
// srv decides who may touch which pane (the caller's own tab) and sends the proven agent name; this applies the value
// the way the person's own zoom does, tells the person with an Undo, and never moves focus. Published to the host as
// `window.__agentmux_zoom`, which it calls in the window that holds the caller's pane.

import { setNotificationAction } from "@/app/notification/usenotification";
import { getBlockComponentModel } from "@/app/store/block-component-registry";
import { pushNotification } from "@/app/store/flash-notifications";
import { listPaneTabs, paneTabCapability, paneTabLabelFor } from "@/app/store/pane-tab-registry";
import { operatorPromptOpen } from "@/app/store/keymodel-dispatch";
import { chromeZoomAtom } from "./chrome-zoom";
import { getBlockZoom, setChromeZoomTo, zoomBlockTo } from "./zoom";
import {
    checkValue,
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
import { DEFAULT_ZOOM, zoomMaxOf } from "./zoom-factor";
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

/** The notice, with Undo: who changed what. The agent's name is the proven one srv sent. */
function announce(agent: string, changes: ZoomChange[]): void {
    const id = `zoom-agent:${agent}`;
    const { title, message } = noticeOf(agent, changes, nameOf);
    const at = Date.now();
    setNotificationAction(`${id}:undo`, () => {
        if (undoable(at, Date.now())) undoNow(agent, changes);
    });
    pushNotification({
        id,
        icon: "fa-magnifying-glass",
        title,
        message,
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: at + UNDO_MS,
        expiresWithActions: true,
        actions: [{ label: "Undo", actionKey: `${id}:undo` }],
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
            title: "Not undone",
            message: "The zoom has changed since, so it was left as it is.",
            timestamp: new Date().toISOString(),
            type: "info",
            expiration: Date.now() + 8000,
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

export type GetReq = { blocks: string[] };
export type SetReq = { agent: string; target: ZoomTarget; block?: string; value: unknown };
export type ResetReq = { agent: string; target: ZoomTarget | "all"; block?: string; blocks?: string[]; chrome?: boolean };
export type UndoReq = { agent: string; token: unknown; panes?: string[] };

/** `get`: the chrome's zoom and each named pane's, with their ranges. */
export function zoomGet(req: GetReq): Record<string, unknown> {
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
export function zoomReset(req: ResetReq): Record<string, unknown> {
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

/** `undo`: what a token's call changed, except what the person has changed since. */
export function zoomUndo(req: UndoReq): Record<string, unknown> {
    const changes = ledger.take(req.agent, req.token);
    if (!Array.isArray(changes)) return changes;
    const scope = req.panes ? new Set(req.panes) : null;
    return { ok: true, ...undoNow(req.agent, changes, scope ? (c) => c.target === "chrome" || scope.has(splitSubject(c.block ?? "").blockId) : undefined) };
}

/** Publishes the API to the host as `window.__agentmux_zoom` (crates/cef `browser_api/zoom_bridge.rs` calls it). */
export function installZoomApi(): void {
    (window as unknown as { __agentmux_zoom: unknown }).__agentmux_zoom = { get: zoomGet, set: zoomSet, reset: zoomReset, undo: zoomUndo };
}
