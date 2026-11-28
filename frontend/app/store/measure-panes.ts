// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The window's side of `measurepanes`: `Pane layout`'s question how big this window draws some of its panes
 * (docs/specs/SPEC_AGENT_PANE_PLACEMENT_FLOATING_2026_11_22.md §2.3). It reads each pane's frame as drawn and answers
 * srv with `pane.floatplaced` and `sizes`. A pane the window does not draw (not in the page, or with no area) is
 * answered with no width or height, never a guess.
 */
import { isRendered } from "@/app/drag/tearoff-snapshot";
import type { MeasuredPane } from "@/types/rpc/MeasuredPane";
import type { MeasurePanesEvent } from "@/types/rpc/MeasurePanesEvent";

type Deps = {
    /** The drawn size of a pane's frame in CSS pixels, or null when it is not in the page. */
    sizeOf: (blockId: string) => { width: number; height: number } | null;
    /** `pane.floatplaced`: tell srv, for the call that waits on it. */
    answer: (args: { request_id: string; sizes: MeasuredPane[] }) => Promise<unknown>;
};

export async function measurePanes(data: MeasurePanesEvent, deps: Deps): Promise<void> {
    const sizes = data.block_ids.map((block_id): MeasuredPane => {
        const size = deps.sizeOf(block_id);
        return size != null && size.width > 0 && size.height > 0 ? { block_id, width: size.width, height: size.height } : { block_id };
    });
    await deps.answer({ request_id: data.request_id, sizes });
}

/**
 * A pane's frame in the live page: the element that carries `data-blockid`. A pane in a tab slot the window keeps
 * laid out but hides (an inactive keep-alive tab) has a real size and no pixels, so it is answered as not drawn.
 */
export function liveSizeOf(blockId: string): { width: number; height: number } | null {
    const frame = [...document.querySelectorAll<HTMLElement>("[data-blockid]")].find((el) => el.getAttribute("data-blockid") === blockId);
    if (frame === undefined || !isRendered(frame)) {
        return null;
    }
    const r = frame.getBoundingClientRect();
    return { width: r.width, height: r.height };
}
