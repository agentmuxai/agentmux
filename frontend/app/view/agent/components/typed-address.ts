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

/** What the linked account is called besides its address: a key by its name, a login that reports only a user name by that. */
export interface BoundName {
    key: boolean;
    name: string;
}

/** One "@" with something on both sides, no spaces, at most an address's length. */
export function isTypedAddress(text: string): boolean {
    return text.length <= 254 && /^[^@\s]+@[^@\s]+$/.test(text);
}

/** Present only for an agent on an account that can take a typed address: it has a record and reports none. */
export interface AddressControl {
    /** The account is a key: its chip keeps the mark of what pays. */
    key: boolean;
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
