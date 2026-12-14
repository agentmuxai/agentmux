// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which kind of Google account a sign-in address is, for an Antigravity (agy) agent: the two kinds get different plans and
 * different refusals (personal: free, Pro or Ultra; Workspace: a "starter quota" unless the admin set it up). agy does not
 * say, so it is read from the address: gmail.com and googlemail.com are personal, any other domain is a Workspace (or other
 * managed) account. A personal account on its own domain is called Workspace here, which is what the plan rules do too.
 */

const PERSONAL_DOMAINS = new Set(["gmail.com", "googlemail.com"]);

export type GoogleAccountKind = "personal" | "workspace";

/** The kind of the Google account behind `email`, or undefined when it is not an address. */
export function googleAccountKind(email: string | undefined): GoogleAccountKind | undefined {
    const at = (email ?? "").trim().toLowerCase().lastIndexOf("@");
    if (at < 1 || at === (email ?? "").trim().length - 1) return undefined;
    const domain = (email ?? "").trim().toLowerCase().slice(at + 1);
    return PERSONAL_DOMAINS.has(domain) ? "personal" : "workspace";
}

/** The plain words for the kind, or undefined for a provider that is not Google's agy or an unreadable address. */
export function accountKindLabel(providerId: string | undefined, email: string | undefined, label: (kind: GoogleAccountKind) => string): string | undefined {
    if (providerId !== "agy") return undefined;
    const kind = googleAccountKind(email);
    return kind ? label(kind) : undefined;
}
