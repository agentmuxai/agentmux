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

/** The strip's pipeline cells are narrower than the section bar's chips, so its line is the built-in maximum itself. */
const STRIP_LONG_STAGE_WORD = 8;

/**
 * A strip name breaks inside a word only when that word is longer than any built-in stage word
 * ("Development", a custom "AwaitingImplementation"). Built-in names never split mid-word in the
 * strip: at an extreme width they wrap at spaces or clip at the cell instead ("Backlog" at
 * 168 px / 200%, where the cell is about 54 CSS px wide).
 */
export function stageStripNameBreaks(name: string): boolean {
    return name.split(/\s+/).some((word) => word.length > STRIP_LONG_STAGE_WORD);
}
