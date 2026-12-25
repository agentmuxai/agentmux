// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Text that differs by system. The base key names no system; a system that needs its own words has its own key. Which
// system to ask for is the caller's: the server's (`knownSrvPlatform`) for what runs there (processes, shells, the
// sign-in's key store), the page's (`getPlatform`) for keys, the browser and this computer's own settings.

/** The key for `system`: its own where it has one, else `base`, which is also the answer until the system is known. */
export function keyForSystem(
    system: NodeJS.Platform | null,
    base: string,
    own: Partial<Record<"win32" | "darwin" | "linux", string>>
): string {
    return own[system as keyof typeof own] ?? base;
}

/** The label keys macOS words its own way: it has a menu bar where the others have a system tray. */
const MAC_LABEL_KEYS = new Set(["settings.sections.notifications"]);

/** The key of a label named by one key everywhere (a section, a link's place): its own on macOS where it has one. */
export function ownLabelKey(system: NodeJS.Platform, base: string): string {
    return system === "darwin" && MAC_LABEL_KEYS.has(base) ? `${base}.darwin` : base;
}
