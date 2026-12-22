// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What this server offers: which of Desktop, Headless and AgentMux Web it is, and its capability table, as the connection's
// `srvinfo` said (docs/specs/SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md). A feature asks a capability by its id
// (`serverCap("account.sign_in")`), never the kind. Until `srvinfo` arrives, and for a srv that predates the table, nothing is
// known: `serverCap` answers undefined and a feature stays in its quiet state rather than guessing. The same holds from the
// moment a connection opens until its own `srvinfo` arrives, so a reconnect to a different server never shows the old one's table.

import { freshSrvInfo } from "@/app/store/srv-info";

type ServerKindName = "desktop" | "headless" | "web";

/** The kind srv reported, or null while it is not known. For the status bar and the diagnostics, not for a feature to branch on. */
export function serverKind(): ServerKindName | null {
    const kind = freshSrvInfo()?.serverKind;
    return kind === "desktop" || kind === "headless" || kind === "web" ? kind : null;
}

/** The value of one capability (`"optional-off-by-default"`, `"yes"`, `"no"`), or undefined while it is not known. */
export function serverCap(id: string): string | undefined {
    return freshSrvInfo()?.caps?.[id];
}

/** A yes/no capability: true only when srv says `yes`. Not known is false: a feature that waits on it stays off. */
export function serverCapOn(id: string): boolean {
    return serverCap(id) === "yes";
}

/** Whether a capability has this value; false while it is not known. */
export function serverCapIs(id: string, value: string): boolean {
    return serverCap(id) === value;
}

/** Whether this server offers a person-driven account sign-in. Unknown keeps the legacy UI behavior. */
export function accountSignInOffered(): boolean {
    const value = serverCap("account.sign_in");
    return value === undefined || value === "offered" || value === "optional-off-by-default";
}
