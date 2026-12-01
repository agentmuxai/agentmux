// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PlayedSound } from "@/app/notification/sound/sound-history";
import { openDestination } from "@/app/deeplinks/open";
import type { DestinationRequest } from "@/app/deeplinks/open-types";
import type { AuditSection } from "./audit-sections";

const PERSON = { source: { kind: "person", via: "click" } } as const;

/** A person's open of an Audit row, through the resolver (R15): the row is a link's place, so it takes the pane's focus
 *  once shown, not the agent filter (SPEC_DEEP_LINK_FOCUS step 4). A row a link can't name opens the Events list. */
async function openAuditRow(dest: DestinationRequest): Promise<void> {
    const out = await openDestination(dest, PERSON);
    if (out.outcome === "refused" && out.reason?.code === "invalid_link") await openAuditSection("events");
}

/** Opens the Audit, or switches the one already in this tab, to the row `sound` came from:
 *  `agentmux://audit/sound/<pane>?event=<sound>&at=<ms>`. */
export function openAuditAtSound(sound: PlayedSound): Promise<void> {
    return openAuditRow({ view: "audit", place: "sound", values: { sound: sound.blockId }, params: { event: sound.event, at: String(sound.at) } });
}

/** Opens the Audit, or switches the one already in this tab, to the row of the jekt whose marker carried `msgId`;
 *  `at` is when it reached its pane: `agentmux://audit/message/<msgid>?at=<ms>`. */
export function openAuditAtMessage(msgId: string, at: number): Promise<void> {
    return openAuditRow({ view: "audit", place: "message", values: { message: msgId }, params: { at: String(at) } });
}

/** Opens the Audit, or switches the one already in this tab, to `section` (the status bar's disk notice opens Storage),
 *  through the resolver (R15). */
export async function openAuditSection(section: AuditSection): Promise<void> {
    await openDestination({ view: "audit", place: "section", values: { section } }, PERSON);
}
