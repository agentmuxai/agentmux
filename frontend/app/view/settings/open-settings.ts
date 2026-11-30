// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Open Settings at a section, as the person's own open, through the resolver (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md
 * R15): the Settings pane already open in this window is shown and pointed at the section, and only when there is none
 * is one made, in this window's tab.
 */

import { openDestination } from "@/app/deeplinks/open";

/** `board` (a board's slug) points a Kanban section at that board's stages. */
export async function openSettingsAt(section: string, board?: string): Promise<void> {
    await openDestination(
        { view: "settings", place: "section", values: { section }, params: board ? { board } : undefined },
        { source: { kind: "person", via: "click" } }
    );
}
