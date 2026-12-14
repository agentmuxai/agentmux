// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pinned folders and recent folders for the Files pane's Places sidebar
 * (docs/specs/SPEC_FILE_BROWSER_PANE_2026_10_01.md §5.5). Both are the person's, not a pane's: every Files pane
 * in the app shows the same lists, kept in the browser storage the window shares (the way the macOS "listed
 * safely" folders are), so a pin made in one pane shows in the others at once.
 *
 * A folder is a path and, for one on an SSH host, the connection's name. Nothing here lists a folder: a
 * recent is recorded only after its first page of rows came back, and the sidebar shows names only, so a
 * protected macOS folder is never listed by Places (§9.1.4).
 */

import { getSettingPref, setSettingPref } from "@/app/store/ui-pref";
import { baseName, samePath } from "./files-path";

/** A folder on this computer (no `connection`) or on an SSH host. */
export interface PlaceRef {
    path: string;
    connection?: string;
}

/** Where an older version kept the lists, in the browser; each is read once if its setting has none. */
const LEGACY_PINNED_KEY = "files:places:pinned";
const LEGACY_RECENT_KEY = "files:places:recent";
/** How many recent folders are kept; the sidebar shows fewer. */
export const MAX_RECENTS = 8;
export const SHOWN_RECENTS = 5;

export function samePlace(a: PlaceRef, b: PlaceRef): boolean {
    return (a.connection ?? "") === (b.connection ?? "") && samePath(a.path, b.path);
}

/** The name a sidebar row shows: the folder's own name, or the path at a drive or share root. */
export function placeLabel(p: PlaceRef): string {
    return baseName(p.path) || p.path;
}

/** The tooltip: where it is, and on which host. */
export function placeTitle(p: PlaceRef): string {
    return p.connection ? `${p.path} on ${p.connection}` : p.path;
}

/** The places in a stored list: the ones with a path, each with its connection when it has one. */
function places(raw: unknown): PlaceRef[] {
    if (!Array.isArray(raw)) return [];
    const out: PlaceRef[] = [];
    for (const v of raw) {
        const r = v as Partial<PlaceRef> | null;
        if (!r || typeof r.path !== "string" || r.path === "") continue;
        out.push(typeof r.connection === "string" && r.connection !== "" ? { path: r.path, connection: r.connection } : { path: r.path });
    }
    return out;
}

const legacy = (key: string) => (): PlaceRef[] | undefined => {
    const raw = localStorage.getItem(key);
    return raw === null ? undefined : (JSON.parse(raw) as PlaceRef[]);
};

// The lists are the `files:pinnedplaces` and `files:recentplaces` settings: the same in every window and browser, and kept
// across an upgrade.
const pinnedSignal = (): PlaceRef[] => places(getSettingPref("files:pinnedplaces", legacy(LEGACY_PINNED_KEY)));
const recentSignal = (): PlaceRef[] => places(getSettingPref("files:recentplaces", legacy(LEGACY_RECENT_KEY)));

/** The pinned folders, in the order they were pinned. */
export const pinnedPlaces = (): PlaceRef[] => pinnedSignal();

/** The recent folders, newest first, without the pinned ones (they show above). */
export const recentPlaces = (): PlaceRef[] => {
    const pinned = pinnedSignal();
    return recentSignal()
        .filter((r) => !pinned.some((p) => samePlace(p, r)))
        .slice(0, SHOWN_RECENTS);
};

export const isPinned = (p: PlaceRef): boolean => pinnedSignal().some((x) => samePlace(x, p));

export function pinPlace(p: PlaceRef): void {
    if (isPinned(p)) return;
    setSettingPref("files:pinnedplaces", [...pinnedSignal(), p]);
}

export function unpinPlace(p: PlaceRef): void {
    setSettingPref("files:pinnedplaces", pinnedSignal().filter((x) => !samePlace(x, p)));
}

export function togglePin(p: PlaceRef): void {
    if (isPinned(p)) unpinPlace(p);
    else pinPlace(p);
}

/** A folder the person opened: first in the recents, once. */
export function addRecent(p: PlaceRef): void {
    setSettingPref("files:recentplaces", [p, ...recentSignal().filter((x) => !samePlace(x, p))].slice(0, MAX_RECENTS));
}

export function clearRecents(): void {
    setSettingPref("files:recentplaces", []);
}

/** For the tests: forget what was read, and what was kept. */
export function resetPlacesForTests(): void {
    setSettingPref("files:pinnedplaces", []);
    setSettingPref("files:recentplaces", []);
}
