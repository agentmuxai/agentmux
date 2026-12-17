// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** How long a copied connection token stays on the clipboard, the same as a Vault copy. */
export const TOKEN_CLIPBOARD_SECS = 30;

/** How long the token stays on screen. Done, or the card closing, drops it sooner. */
export const TOKEN_ON_SCREEN_MS = 2 * 60 * 1000;

/** What a new header connection may do until the person allows more on its row. */
export const TOKEN_SCOPES = ["tasks", "status"] as const;

/** A connection's name is 2 to 60 characters once the surrounding space is gone. */
export function tokenNameOk(name: string): boolean {
    const length = [...name.trim()].length;
    return length >= 2 && length <= 60;
}

/** A connection token the window just received. The caller drops it when the panel closes. */
export interface MintedToken {
    /** The new connection. The section remembers this id so the card does not close when the list gains it. */
    id: string;
    token: string;
    /** Unix seconds, or null when the answer gave no expiry. */
    expiresAt: number | null;
}

/** The day a token stops working, for the person reading the panel. */
export function tokenExpiresOn(seconds: number): string {
    return new Date(seconds * 1000).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
}

/**
 * Copy `token`, then clear the clipboard after {@link TOKEN_CLIPBOARD_SECS} if it still holds that token.
 * A newer copy is left alone. The token is not stored.
 */
export async function copyThenClear(
    token: string,
    write: (text: string) => Promise<void>,
    read: () => Promise<string>,
    after: (ms: number, run: () => void) => void,
): Promise<number> {
    await write(token);
    after(TOKEN_CLIPBOARD_SECS * 1000, () => {
        void clearIfHeld(token, write, read);
    });
    return TOKEN_CLIPBOARD_SECS;
}

/** Clear `token` only while the clipboard still holds it. */
async function clearIfHeld(token: string, write: (text: string) => Promise<void>, read: () => Promise<string>): Promise<void> {
    try {
        if ((await read()) === token) await write("");
    } catch {
        // The clipboard could not be read. Leave what is there.
    }
}
