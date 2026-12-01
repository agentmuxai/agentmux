// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { FloatingPaneEntry } from "@/store/global";
import { floaterName, readFloater } from "./floater-chips";
import { readObject } from "./floater-read";

// Readable label for a floating pane. Resolution order:
//   1. the type of the tab the floater has selected (title-cased, e.g. "Agent", "Terminal")
//   2. workspace name
//   3. positional fallback "Pane N"
export function resolveFloatingName(entry: FloatingPaneEntry, idx: number): string {
    return floaterName(readFloater(readObject, entry.windowId), idx);
}
