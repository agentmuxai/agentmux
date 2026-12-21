// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createMemo, type Accessor } from "solid-js";
import { getSettingsKeyAtom } from "@/app/store/block-atom-cache";

/** The setting for the line height of the tool-call rows of an agent pane (a unitless multiple of the row's font size). */
export const TOOL_ROW_LINE_HEIGHT_SETTING = "agent:toolrowlineheight";
/** The line height when the setting is unset or not a number in range. Before the setting existed the rows took the pane's 1.35. */
export const TOOL_ROW_LINE_HEIGHT_DEFAULT = 1.25;
/** The shortest and tallest a row can be made. Below 1 the lines of a wrapped detail would overlap; above 2 a row is no longer a row. */
export const TOOL_ROW_LINE_HEIGHT_MIN = 1;
export const TOOL_ROW_LINE_HEIGHT_MAX = 2;
/** What the Settings field steps by. */
export const TOOL_ROW_LINE_HEIGHT_STEP = 0.05;

/** Setting -> line height: a finite number, held to the range; anything else is the default. */
export function resolveToolRowLineHeight(setting: unknown): number {
    if (typeof setting !== "number" || !Number.isFinite(setting)) return TOOL_ROW_LINE_HEIGHT_DEFAULT;
    return Math.min(TOOL_ROW_LINE_HEIGHT_MAX, Math.max(TOOL_ROW_LINE_HEIGHT_MIN, setting));
}

/**
 * The value of `--agent-tool-row-line-height` for an agent pane, set once on the pane root and read by the tool rows
 * (`.agent-tool-summary`). A unitless multiple, so it follows the pane's font size and so the chrome zoom. A change in Settings
 * reaches open panes with no reload.
 */
export function useToolRowLineHeight(): Accessor<string> {
    const setting = getSettingsKeyAtom("agent:toolrowlineheight");
    return createMemo(() => String(resolveToolRowLineHeight(setting())));
}
