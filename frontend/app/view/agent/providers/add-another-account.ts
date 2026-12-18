// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The providers whose agent chip menu offers "Sign in with another account…", and what its sign-in panel calls the
// sign-in on screen (docs/specs/SPEC_ACCOUNT_MENU_ON_EVERY_HARNESS_2026_12_18.md §4.2). One list for the chip menu, the
// unavailable panel and the panel the menu opens, so they cannot drift. A provider is here when each of its accounts has
// a folder of its own and the in-app login panel (`ProviderLoginPanel`) signs it in.

import { resolveProviderAlias } from "./catalog";

const BRANDS: Record<string, string> = {
    claude: "Anthropic",
    codex: "ChatGPT",
    grok: "Grok",
    agy: "Google",
    // copilot: "GitHub" joins when its token is shown to be kept per sign-in (spec §6 V1): it lives in the OS keychain, and a
    // token shared between folders would let a new sign-in replace the current user's.
};

/** The brand the sign-in panel names for `providerId`, when it can add another account. */
export function addAnotherBrand(providerId: string | undefined): string | undefined {
    return BRANDS[resolveProviderAlias(providerId ?? "")];
}

/** Whether an agent of `providerId` can sign in another account from its chip menu. */
export function accountsCanAddAnother(providerId: string | undefined): boolean {
    return addAnotherBrand(providerId) !== undefined;
}

/** The providers whose accounts each have a folder of their own: an agent of one has an account menu on its chip, whatever
 *  the number of accounts, so the person can always sign in again or choose another (spec §4.1). */
const WITH_ACCOUNTS = new Set(["claude", "codex", "copilot", "muse", "grok", "agy", "gemini"]);

/** Whether an agent of `providerId` has accounts to choose between and sign in to. */
export function providerHasAccounts(providerId: string | undefined): boolean {
    return WITH_ACCOUNTS.has(resolveProviderAlias(providerId ?? ""));
}
