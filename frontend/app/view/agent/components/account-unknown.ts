// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { middleTruncate } from "./composer-forms";

/**
 * Providers whose sign-in AgentMux reads the address (or the user name) of from the harness's own files, when it can.
 * When it cannot, the composer says so by name ("Muse account (email unknown)") instead of the bare "Logged in", so the
 * person sees an account is there and that its address is what is missing.
 */
const NAMED: Record<string, string> = { muse: "Muse", copilot: "Copilot", grok: "Grok" };

/** The chip's text and its hover for a signed-in account of `providerId` whose address is unknown; undefined for any other provider. */
export function unknownAccount(providerId: string | undefined): { label: string; why: string } | undefined {
    const provider = providerId ? NAMED[providerId] : undefined;
    if (!provider) return undefined;
    return { label: t("composerStrip.accountUnknown", { provider }), why: t("composerStrip.accountUnknownWhy", { provider }) };
}

/**
 * `label` cut to `room` characters for a narrow chip. An unknown-address label that does not fit whole gives way to a
 * short one first ("Muse (no email)"), so a narrow chip still reads as a statement and not half a sentence.
 */
export function fitChipLabel(label: string, room: number, providerId: string | undefined): string {
    const unknown = unknownAccount(providerId);
    if (unknown && label === unknown.label && label.length > room) return middleTruncate(`${NAMED[providerId!]} (no email)`, room);
    return middleTruncate(label, room);
}
