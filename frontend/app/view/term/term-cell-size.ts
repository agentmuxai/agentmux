// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The size of one character cell of each terminal, by block id, in the pixels the terminal itself measures. A tab
 * mirrored from tmux divides its area by this to say how many columns and rows its window has
 * (app/tab/tmux-window-size.ts). A terminal notes it each time it fits itself and forgets it when it is disposed.
 */

export interface CellSize {
    width: number;
    height: number;
}

const cells = new Map<string, CellSize>();

export function noteCellSize(blockId: string, width: number, height: number): void {
    if (width > 0 && height > 0) cells.set(blockId, { width, height });
}

export function forgetCellSize(blockId: string): void {
    cells.delete(blockId);
}

/** The cell size of the first of these blocks that has one. */
export function cellSizeOf(blockIds: readonly string[]): CellSize | null {
    for (const id of blockIds) {
        const size = cells.get(id);
        if (size) return size;
    }
    return null;
}
