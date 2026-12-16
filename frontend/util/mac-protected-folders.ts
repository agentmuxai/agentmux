// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which folders macOS guards with a privacy prompt, and which of them the
 * person has already let this release into.
 *
 * On macOS the first read or listing inside Desktop, Documents, Downloads,
 * iCloud Drive, a volume, or another app's data makes the system ask "AgentMux
 * would like to access files in your Documents folder". That is right when
 * the person just asked for the folder and wrong when AgentMux reads it by
 * itself at launch. A feature that would read such a folder on its own first
 * shows its notice and reads after the person says Open.
 *
 * The lookup is by path text only: it never touches the disk. The Rust twin is
 * `agentmux_common::macos_protected`.
 */

import { isMacOS } from "@/util/platformutil";

export type MacProtectedFolder = {
    /** The folder to remember a consent under, absolute and as spelled in `home`. All volumes share
     *  `/Volumes`, as the Files pane has always keyed them. */
    root: string;
    /** What to call it in a sentence ("Documents", "Mail", the volume's name). */
    label: string;
};

/** Folders under `~/Library` that hold other apps' data behind a prompt. */
const LIBRARY_APP_DATA = new Set([
    "mail",
    "messages",
    "safari",
    "calendars",
    "reminders",
    "containers",
    "group containers",
    "suggestions",
    "homekit",
    "metadata",
    "ichat",
    "cookies",
]);

function parts(path: string): string[] {
    return path.split("/").filter((p) => p !== "");
}

/**
 * The protected folder `path` is in (or is), judged as macOS would whatever
 * this OS is, or `null`. `home` is the person's home folder. A relative path or
 * one with `..` is never judged: callers pass the path the host will use. Names
 * compare ignoring case, as APFS does by default.
 */
export function macProtectedFolderIn(path: string, home: string): MacProtectedFolder | null {
    const p = path.replace(/\\/g, "/");
    if (!p.startsWith("/") || parts(p).includes("..")) return null;
    const pp = parts(p);
    const lower = pp.map((s) => s.toLowerCase());
    if (lower[0] === "volumes" && pp.length >= 2) return { root: "/Volumes", label: pp[1] };
    const hp = parts(home.replace(/\\/g, "/"));
    if (hp.length === 0 || pp.length <= hp.length) return null;
    if (!hp.every((s, i) => s.toLowerCase() === lower[i])) return null;
    const under = (n: number) => `/${pp.slice(0, hp.length + n).join("/")}`;
    switch (lower[hp.length]) {
        case "desktop":
            return { root: under(1), label: "Desktop" };
        case "documents":
            return { root: under(1), label: "Documents" };
        case "downloads":
            return { root: under(1), label: "Downloads" };
        case "library": {
            const next = lower[hp.length + 1];
            if (next === "mobile documents") return { root: under(2), label: "iCloud Drive" };
            if (next != null && LIBRARY_APP_DATA.has(next)) return { root: under(2), label: pp[hp.length + 1] };
            return null;
        }
        default:
            return null;
    }
}

/** [`macProtectedFolderIn`] on a Mac, `null` elsewhere (no other OS asks). */
export function macProtectedFolder(path: string, home: string): MacProtectedFolder | null {
    return isMacOS() ? macProtectedFolderIn(path, home) : null;
}

// ── Consent ──────────────────────────────────────────────────────────────

/**
 * Folders let into in this release of the app, so they are not asked about
 * again: keyed by version, since macOS forgets grants when the app's identity
 * changes with each release (spec §9.1.1 fact 8). Shared by every pane that
 * gates a protected folder (Files, Editor).
 */
function consentKey(): string {
    let version = "";
    try {
        // `window.api` rather than getApi(), which warns when it's missing (tests).
        version = window.api?.getAboutModalDetails?.()?.version ?? "";
    } catch {
        // No host API: one key for all.
    }
    return `files:tcc-safe:${version}`;
}

export function loadConsentedFolders(): Set<string> {
    try {
        const raw = localStorage.getItem(consentKey());
        return new Set(raw ? (JSON.parse(raw) as string[]) : []);
    } catch {
        return new Set();
    }
}

export function rememberConsentedFolder(root: string): void {
    try {
        const roots = loadConsentedFolders();
        roots.add(root);
        localStorage.setItem(consentKey(), JSON.stringify([...roots]));
    } catch {
        // Storage full or unavailable: the pane will just explain again.
    }
}
