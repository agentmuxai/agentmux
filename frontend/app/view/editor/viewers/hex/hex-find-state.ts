// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The find strip's state: the pattern typed, its mode, the search in flight
 * and what it found. One search at a time: a newer one, an edit and closing
 * the strip all end the one running. docs/specs/SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.4.5.
 */

import { createMemo, createSignal, type Accessor } from "solid-js";
import { findMatch, patternFor, type FindMode, type SearchCall } from "./hex-find";
import { offsetText } from "./hex-layout";
import { createFindStrip, searchBytesOnSrv, whenFileChanges } from "../find-state";

export interface HexFindParts {
    /** The file on disk; "" for dropped bytes, which srv cannot search. */
    path: Accessor<string>;
    size: Accessor<number>;
    /** Bumps when the file on disk changed and the viewer reloaded: a search begun before it read the old bytes. */
    revision?: Accessor<number>;
    /** The selection: a search starts past its end (before its start, going backward). */
    lo: Accessor<number>;
    hi: Accessor<number>;
    /** Select `length` bytes from `offset`, scrolled into view. */
    select: (offset: number, length: number) => void;
    /** Back to the grid. */
    focusGrid: () => void;
    /** Tests give their own search. */
    call?: SearchCall;
}

export function createHexFind(o: HexFindParts) {
    const { open, text, status, busy, setText, setStatus, stop, beginRun, isCurrent, endRun, openStrip, closeStrip, bindInput } =
        createFindStrip(o.focusGrid);
    const [mode, setModeSignal] = createSignal<FindMode>("hex");
    const pattern = createMemo(() => patternFor(mode(), text()));
    const error = (): string => {
        const p = pattern();
        return p && "error" in p ? p.error : "";
    };
    whenFileChanges(
        o.revision,
        () => {
            stop();
            setStatus("");
        },
        busy
    );
    const edit = (next: string) => {
        stop();
        setText(next);
        setStatus("");
    };
    const setMode = (next: FindMode) => {
        stop();
        setModeSignal(next);
        setStatus("");
    };
    const go = async (backward: boolean): Promise<void> => {
        const p = pattern();
        if (!p || "error" in p || !o.size() || !o.path()) return;
        const mine = beginRun();
        try {
            const r = await findMatch({
                call: o.call ?? searchBytesOnSrv,
                path: o.path(),
                hex: p.hex,
                size: o.size(),
                cursor: backward ? o.lo() : o.hi(),
                backward,
                cancelled: () => !isCurrent(mine),
            });
            if (!isCurrent(mine) || !r) return;
            if (r.found && r.offset >= o.size()) {
                setStatus("The file changed; search again");
            } else if (r.found) {
                o.select(r.offset, r.length);
                setStatus(`Found at 0x${offsetText(r.offset, 1)}${r.wrapped ? ", from the other end of the file" : ""}`);
            } else {
                setStatus("No match");
            }
        } catch (e) {
            if (isCurrent(mine)) setStatus(`Couldn't search: ${e instanceof Error ? e.message : String(e)}`);
        } finally {
            endRun(mine);
        }
    };
    const close = () => closeStrip(stop);
    return {
        open,
        mode,
        text,
        status,
        busy,
        error,
        canSearch: () => !!o.path() && o.size() > 0,
        setMode,
        edit,
        next: () => void go(false),
        previous: () => void go(true),
        openStrip,
        close,
        bindInput,
    };
}

export type HexFind = ReturnType<typeof createHexFind>;
