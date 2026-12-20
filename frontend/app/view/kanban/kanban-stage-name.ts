// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Built-in stage words ("Research", "Released", "progress") are at most 8 letters. */
const LONG_STAGE_WORD = 12;

/**
 * A name breaks inside a word only when that word is longer than a normal stage word.
 * Shorter names stay whole and wrap at spaces, even in a 168 px pane at 200% zoom.
 */
export function stageNameBreaks(name: string): boolean {
    return name.split(/\s+/).some((word) => word.length > LONG_STAGE_WORD);
}
