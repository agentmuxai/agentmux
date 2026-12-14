// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { openDestination } from "./open";
import type { PersonVia } from "./open-types";

/** A person's open of `view` itself, at no place in it: its pane brought forward, or a new one (R15, the openers of a
 *  bare view in §2.2 of docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md). */
export async function openViewForPerson(view: string, via: PersonVia = "click"): Promise<void> {
    await openDestination({ view }, { source: { kind: "person", via } });
}

/** A person's open of `view` on one of its sections (`agentmux://audit/conversations`): its pane brought forward and
 *  switched to the section, or a new one on it. */
export async function openSectionForPerson(view: string, section: string, via: PersonVia = "click"): Promise<void> {
    await openDestination({ view, place: "section", values: { section } }, { source: { kind: "person", via } });
}

/** A person's open of the Kanban on one board (`agentmux://kanban/board/<slug>`). */
export async function openKanbanBoard(board: string, via: PersonVia = "click"): Promise<void> {
    await openDestination({ view: "kanban", place: "board", values: { board } }, { source: { kind: "person", via } });
}
