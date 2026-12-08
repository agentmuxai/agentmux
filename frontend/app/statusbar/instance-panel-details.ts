// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the version panel tells a person or a supporter about this AgentMux, as rows of label and value, and the same as
 * plain text for "Copy details". Pure: the panel (InstancePanelDetails.tsx) reads the host, the update status and the
 * settings, and this turns them into words. Nothing here is a secret: no token, key, account or path other than the data
 * folder.
 */

import { formatUtcTimestamp } from "@/util/format-time";
import type { AppUpdateStatus } from "@/types/rpc/AppUpdateStatus";
import type { HostPanelFacts } from "@/types/rpc/HostPanelFacts";
import type { SharedFolderFacts } from "@/types/rpc/SharedFolderFacts";
import type { SharedFolderUser } from "@/types/rpc/SharedFolderUser";
import type { AboutDetails } from "./instance-panel-state";

/** How an install says it was installed (`AppUpdateStatus.install`), in plain words. */
const INSTALL_WORDS: Record<string, string> = {
    "windows-portable": "Windows, portable",
    "windows-setup": "Windows, installer",
    "windows-store": "Windows, Microsoft Store",
    "macos-app": "macOS app",
    "linux-appimage": "Linux, AppImage",
    "linux-portable": "Linux, portable",
    "linux-package": "Linux, package manager",
};

export function installWords(install: string | undefined): string | null {
    if (install == null || install === "" || install === "unknown") return null;
    return INSTALL_WORDS[install] ?? install;
}

/** What the last update check found, in a few words; null before the host has said. When it was is `lastCheckLine`. */
export function updateLine(update: AppUpdateStatus | null): string | null {
    if (update == null) return null;
    switch (update.state) {
        case "up-to-date":
            return "Up to date";
        case "available":
            return `${update.latest ? `v${update.latest}` : "A newer release"} is available`;
        case "local-build":
            return `A local build${update.latest ? `; latest release v${update.latest}` : ""}`;
        default:
            return update.checked_ms > 0 ? "Unknown" : "Not checked yet";
    }
}

/** When the last update check answered; null when it has not. */
export function lastCheckLine(update: AppUpdateStatus | null): string | null {
    return update != null && update.checked_ms > 0 ? formatUtcTimestamp(update.checked_ms) : null;
}

/** Who uses the shared data folder, in a few words; null when this srv has none to share. */
export function sharedFolderLine(folder: SharedFolderFacts | null | undefined): string | null {
    if (folder == null) return null;
    const who = (u: SharedFolderUser) => `${u.headless ? "Headless server" : "Desktop"} v${u.version}${u.channel ? ` (${u.channel})` : ""}`;
    if (!folder.shared) return "Not used by this one";
    if (folder.others.length === 0) return "Only this one";
    return [`${who(folder.own)} (this one)`, ...folder.others.map(who)].join(" + ");
}

export interface DetailsInput {
    about: AboutDetails;
    update: AppUpdateStatus | null;
    /** `update:auto` (check in the background) and `update:autodownload`, both on unless set false. */
    autoUpdate: { check: boolean; download: boolean };
    /** What the Microsoft Store itself said, for a Store install (`storeUpdateLine`); undefined for any other install. */
    storeLine?: string | null;
    /** `host.facts`, when srv answered it: when this version was installed, and who shares the data folder. */
    facts?: HostPanelFacts | null;
    /** The host's data folder, when the host that runs this page reports it; else null. */
    dataDir: string | null;
    isDev: boolean;
}

export type DetailRow = [label: string, value: string];

/** Every row the panel's extra block and the copied text show, in order; a row with nothing to say is left out. */
export function detailRows(input: DetailsInput): DetailRow[] {
    const { about, update, autoUpdate, dataDir } = input;
    const rows: DetailRow[] = [["Version", `v${about.version}${input.isDev ? " (dev)" : ""}`]];
    const add = (label: string, value: string | null | undefined) => {
        if (value) rows.push([label, value]);
    };
    // The build label says more than the version only for a build that is not a plain release (a local build's own label).
    add("Build", about.buildLabel && about.buildLabel !== about.version ? about.buildLabel : null);
    add("Channel", about.channel);
    add("Commit", about.gitHash);
    add("Installed as", installWords(update?.install));
    add("Installed on", input.facts?.installed_ms ? formatUtcTimestamp(input.facts.installed_ms) : null);
    add("Runtime", [about.platform, about.arch].filter(Boolean).join(" · "));
    add("CEF", about.cefVersion);
    add("Built", about.buildTime ? formatUtcTimestamp(about.buildTime) : null);
    // A Store install is updated by the Store: its answer, not GitHub's, is what the last check found.
    add("Updates", input.storeLine !== undefined ? input.storeLine : updateLine(update));
    // The Store's line says when it asked in its own words.
    add("Last check", input.storeLine !== undefined ? null : lastCheckLine(update));
    add("Update checks", autoUpdate.check ? "Automatic" : "Only when asked");
    add("Update download", autoUpdate.download ? "Automatic" : "Only when asked");
    add("Data folder", dataDir);
    add("Shared folder", sharedFolderLine(input.facts?.shared_folder));
    return rows;
}

/** The rows as plain text for a bug report, under a heading line. */
export function detailsText(input: DetailsInput): string {
    return ["AgentMux details", ...detailRows(input).map(([label, value]) => `${label}: ${value}`)].join("\n");
}
