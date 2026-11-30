// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PlayedSound } from "@/app/notification/sound/sound-history";
import { openDestination } from "@/app/deeplinks/open";
import { openOrFocusPaneByView } from "@/app/store/block-component-registry";
import { sectionKeyOf } from "@/app/store/pane-sections";
import type { AuditSection } from "./audit-sections";
import { encodeSoundRef } from "./audit-sound";
import { encodeMessageRef } from "./audit-message";
import { readPaneClaims } from "@/app/deeplinks/open-deps";
import { AUDIT_MESSAGE_META_KEY, AUDIT_SOUND_META_KEY } from "./audit-shared";

/**
 * A person's click on a row's way into the Audit: the row is a link's place, so the pane's default focus is claimed
 * from the pane's first moment and the row takes focus once shown (SPEC_DEEP_LINK_FOCUS_2026_11_30.md F1, step 4).
 */
function claimed(meta: Record<string, string>): Record<string, unknown> {
    readPaneClaims();
    return { ...meta, "deeplink:claim": Date.now(), "deeplink:focus": true };
}

/** Opens the Audit, or switches the one already in this tab, to the row `sound` came from. */
export function openAuditAtSound(sound: PlayedSound): Promise<void> {
    const meta = claimed({ [sectionKeyOf("audit")]: "events", [AUDIT_SOUND_META_KEY]: encodeSoundRef(sound) });
    return openOrFocusPaneByView("audit", { meta: { view: "audit", ...meta } }, meta);
}

/** Opens the Audit, or switches the one already in this tab, to the row of the jekt whose marker carried `msgId`;
 *  `at` is when it reached its pane. */
export function openAuditAtMessage(msgId: string, at: number): Promise<void> {
    const meta = claimed({ [sectionKeyOf("audit")]: "events", [AUDIT_MESSAGE_META_KEY]: encodeMessageRef(msgId, at) });
    return openOrFocusPaneByView("audit", { meta: { view: "audit", ...meta } }, meta);
}

/** Opens the Audit, or switches the one already in this tab, to `section` (the status bar's disk notice opens Storage),
 *  through the resolver (R15). */
export async function openAuditSection(section: AuditSection): Promise<void> {
    await openDestination({ view: "audit", place: "section", values: { section } }, { source: { kind: "person", via: "click" } });
}
