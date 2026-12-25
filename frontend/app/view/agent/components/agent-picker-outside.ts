// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What AgentMux does outside its own folders, as the New agent intro lists it: only what is true of the system its
// server runs on (which is not always the page's) and of the kind of server it is, in the words true there. Nothing
// system-specific is listed until the server has said what it is.

import { freshSrvInfo } from "@/app/store/srv-info";

const KEY = "agentPicker.templates.intro.";

/** The i18n keys of the lines, in order; none for AgentMux Web, where nothing is installed on the person's computer. */
export function outsideLines(): string[] {
    const info = freshSrvInfo();
    const platform = info?.platform;
    if (info?.serverKind === "web") return [];
    // Headless is installed by the install script, which puts the command on the PATH on every system.
    const headless = info?.serverKind === "headless";
    const windowsOrMac = platform === "win32" || platform === "darwin";
    const lines: string[] = [];
    // The desktop app's Windows installer changes no PATH; on macOS only the Homebrew install does, and on Linux
    // only a package does (an AppImage or the portable archive puts nothing there).
    if (headless && (platform === "linux" || windowsOrMac)) lines.push("path");
    else if (platform === "linux") lines.push("pathPackage");
    else if (platform === "darwin") lines.push("pathHomebrew");
    lines.push(headless ? "service" : "start");
    lines.push(windowsOrMac ? "pairingAsks" : "pairing");
    return lines.map((line) => KEY + line);
}
