// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the one Google tile holds: its rows, which account belongs to which, and where a link to a card lands
// (docs/specs/SPEC_CONNECTORS_ONE_TILE_PER_VENDOR_2026_12_27.md §2, §6). Pure.

import type { Way } from "@/app/view/accounts/GoogleConnectChoice";
import { SERVICES, serviceState, type GoogleService } from "@/app/view/accounts/google-services";
import type { Account } from "@/app/view/identity/identity-model";

/** The service rows, in the order they are shown. */
export const GOOGLE_ROWS = ["gmail", "calendar", "drive", "gemini", "vertex"] as const;
export type GoogleRow = (typeof GOOGLE_ROWS)[number];

/** The services whose access is a Google sign-in's scopes, in row order. */
export const SIGN_IN_SERVICES: GoogleService[] = ["gmail", "calendar", "drive"];

export const serviceInfo = (service: GoogleService) => SERVICES.find((x) => x.service === service)!;

/** An Antigravity sign-in, or a Gemini CLI one kept for an agent already on it: it signs in for Gemini, not for a service. */
export const isGeminiAccount = (a: Pick<Account, "provider">): boolean => ["agy", "gemini"].includes(a.provider);

export const serviceOn = (a: Account, service: GoogleService): boolean =>
    !isGeminiAccount(a) && serviceState(serviceInfo(service), a.context.granted_scopes ?? []) !== "off";

/** The names of what `accounts` let agents use, in row order. */
export function servicesOn(accounts: readonly Account[]): string[] {
    const on = SIGN_IN_SERVICES.filter((s) => accounts.some((a) => serviceOn(a, s))).map((s) => serviceInfo(s).label);
    return accounts.some(isGeminiAccount) ? [...on, "Gemini"] : on;
}

/** Where "Connect Google" goes for a row, while there is no tile to open it in. */
export const connectWay = (row: GoogleRow): Way =>
    row === "gemini" ? "antigravity" : row === "vertex" ? "key" : row;

/** The card a link's key names (`connectors:card`): the service names are rows of the Google tile. */
export function linkTarget(key: string): { key: string; row: GoogleRow | null } {
    const row = GOOGLE_ROWS.find((r) => r === key) ?? null;
    return row ? { key: "google", row } : { key, row: null };
}
