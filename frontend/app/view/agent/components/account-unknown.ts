// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { middleTruncate } from "./composer-forms";

/** The names the chip calls each harness's account by. One that is not listed goes by its id. */
const NAMED: Record<string, string> = {
    agy: "Antigravity",
    claude: "Claude",
    codex: "Codex",
    copilot: "Copilot",
    dsh: "DeepSeek",
    gemini: "Gemini",
    grok: "Grok",
    hermes: "Hermes",
    muse: "Muse",
    opencode: "OpenCode",
    pi: "Pi",
};

const nameOf = (providerId: string): string => NAMED[providerId] ?? providerId;

/**
 * The chip's text and its hover for a signed-in account of `providerId` whose address is unknown: the composer says an
 * account is there and that its address is what is missing ("Muse account (email unknown)"), for every harness.
 */
export function unknownAccount(providerId: string | undefined): { label: string; why: string; name: string } {
    if (!providerId) return { label: t("composerStrip.accountUnknownBare"), why: t("composerStrip.signedInProvider"), name: "" };
    const provider = nameOf(providerId);
    return { label: t("composerStrip.accountUnknown", { provider }), why: t("composerStrip.accountUnknownWhy", { provider }), name: provider };
}

/** The chip's text for an account that has no address and can be given one; a key keeps its mark. */
export function addAddressLabel(providerId: string | undefined, key: boolean): string {
    return t(key ? "composerStrip.accountAddEmailKey" : "composerStrip.accountAddEmail", { provider: unknownAccount(providerId).name });
}

/**
 * `label` cut to `room` characters for a narrow chip. An unknown-address label that does not fit whole gives way to a
 * short one first ("Muse (no email)"), and that to the provider's name alone ("Muse") when it does not fit either, so a
 * narrow chip still reads as a word or a statement and not half a sentence ("Copilot (no em…"). The hover says the rest.
 */
export function fitChipLabel(label: string, room: number, providerId: string | undefined): string {
    if (label.length > room && (label === addAddressLabel(providerId, false) || label === addAddressLabel(providerId, true))) {
        return middleTruncate(t("composerStrip.accountAddEmailShort"), room);
    }
    if (providerId && label === unknownAccount(providerId).label && label.length > room) {
        const provider = nameOf(providerId);
        const short = t("composerStrip.accountUnknownShort", { provider });
        return middleTruncate(short.length <= room ? short : provider, room);
    }
    return middleTruncate(label, room);
}
