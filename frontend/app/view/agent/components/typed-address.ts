// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An address typed for an account, on the agent pane's side: what may be typed (srv checks the same way,
 * `typed_address`) and what the chip's account hook hands the strip.
 */

import { t } from "@/app/i18n/i18n";

/** Who typed an address, and that nothing checked it: `by` is the agent, or null for the person. */
export const typedNoteText = (by: string | null | undefined): string =>
    by ? t("composerStrip.typedByAgent", { agent: by }) : t("composerStrip.typedByPerson");

/** One "@" with something on both sides, no spaces, at most an address's length. */
export function isTypedAddress(text: string): boolean {
    return text.length <= 254 && /^[^@\s]+@[^@\s]+$/.test(text);
}

/** Present only for an agent on a browser sign-in that reports no address. */
export interface AddressControl {
    /** No address at all: the chip says "add email", and a click opens the panel. */
    missing: boolean;
    /** The typed address, "" when none. */
    value: string;
    /** Who typed it: null the person, else the agent. Undefined while there is none. */
    by?: string | null;
    open: boolean;
    openPanel: () => void;
    close: () => void;
    save: (email: string) => Promise<unknown>;
}
