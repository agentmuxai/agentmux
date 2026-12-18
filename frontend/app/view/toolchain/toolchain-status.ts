// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the Toolchain pane's cards say, as plain functions of a row's facts:
 * the status dot, the line under the name, and the short notes in the footer.
 * Kept apart from the view so the wording can be tested without rendering.
 */

import type { StatusTone } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { DriftResult } from "@/app/view/agent/providers/version-drift";

export interface ToolFacts {
    loading: boolean;
    found: boolean;
    optional?: boolean;
    version?: string;
    source?: string;
    kind: "core" | "local" | "provider";
    /** Muse Code is installed on Windows, but its sandbox setup hasn't run yet. */
    setupNeeded?: boolean;
}

interface ToolStatus {
    tone: StatusTone;
    /** The dot's tooltip and spoken name. */
    label: string;
    /** The line under the card's name. */
    subtitle: string;
    /** A required tool that is missing, or one the user can update: the card asks for the user. */
    attention: boolean;
}

/** The card's dot and subtitle for a tool, given how its version compares with the pin. */
export function toolStatus(row: ToolFacts, drift: DriftResult): ToolStatus {
    if (row.loading) {
        return { tone: "busy", label: t("memory.dreams.state.checking"), subtitle: t("toolchain.prune.checking"), attention: false };
    }
    if (!row.found) {
        return row.optional
            ? { tone: "idle", label: t("toolchainStatus.notInstalledOptional"), subtitle: t("toolchainStatus.optional"), attention: false }
            : { tone: "warn", label: t("toolchainStatus.notFound"), subtitle: t("toolchainStatus.notFound"), attention: true };
    }
    const subtitle = row.version ?? t("toolchain.systemInstall.installed");
    if (row.setupNeeded) {
        return { tone: "warn", label: t("museSandbox.setupNeeded"), subtitle, attention: true };
    }
    if (drift.drift === "behind-pin") {
        return { tone: "warn", label: t("toolchainStatus.updateAvailable", { version: String(drift.pinned) }), subtitle, attention: false };
    }
    return { tone: "ok", label: t("toolchain.systemInstall.installed"), subtitle, attention: false };
}

/** A footer note and, where it needs one, the longer explanation for its tooltip. */
interface ToolNote {
    text: string;
    title?: string;
}

/**
 * The footer notes of an installed tool: where it came from, and how it sits
 * against the version AgentMux validated. A pin that trails upstream is ours to
 * bump, so it is shown quietly and never as something to do.
 */
export function toolNotes(row: ToolFacts, drift: DriftResult): ToolNote[] {
    if (row.loading || !row.found) return [];
    const notes: ToolNote[] = [];
    if (row.setupNeeded) notes.push({ text: t("museSandbox.setupNeeded"), title: t("museSandbox.setupNeededTip") });
    if (row.source === "local_install") notes.push({ text: t("toolchainStatus.managed") });
    if (row.kind === "provider" && row.source === "system_path") {
        notes.push({
            text: t("toolchainStatus.yourInstall"),
            title: t("toolchainStatus.yourInstallTip"),
        });
    }
    if (drift.drift === "behind-pin") {
        notes.push({
            text: t("toolchainStatus.versionAvailable", { version: String(drift.pinned) }),
            title: t("toolchainStatus.validatedAgainst", { pinned: String(drift.pinned), installed: String(drift.installed) }),
        });
    } else if (drift.drift === "current") {
        notes.push({ text: t("toolchainStatus.upToDate") });
    } else if (drift.drift === "ahead-of-pin") {
        notes.push({
            text: t("toolchainStatus.aheadOfPin"),
            title: t("toolchainStatus.aheadOfPinTip", { pinned: String(drift.pinned) }),
        });
    }
    if (drift.currency === "pin-behind-upstream") {
        const versions = { pinned: String(drift.pinned), latest: String(drift.latest) };
        notes.push({
            text: t("toolchainStatus.pinUpstream", versions),
            // Behind the pin there IS something to do (update to the pin), so the note
            // must not say otherwise right above the Update button.
            title:
                t("toolchainStatus.pinUpstreamTip", versions) +
                (drift.drift === "behind-pin" ? "" : ` ${t("toolchainStatus.oursToBump")}`),
        });
    }
    return notes;
}

interface WidgetFacts {
    cliLoading: boolean;
    cliFound: boolean;
    healthLoading: boolean;
    running: boolean;
    installKind: "pip" | "npm" | "manual";
}

/** The card's dot and subtitle for an external widget. */
export function widgetStatus(w: WidgetFacts, port: number): { tone: StatusTone; label: string; subtitle: string } {
    if (w.running) {
        return { tone: "ok", label: t("swarm.bucket.running"), subtitle: t("toolchainStatus.runningOnPort", { port: String(port) }) };
    }
    if (w.cliLoading || w.healthLoading) {
        return { tone: "busy", label: t("memory.dreams.state.checking"), subtitle: t("toolchain.prune.checking") };
    }
    if (w.cliFound) {
        const stopped = t("toolchainStatus.installedNotRunning");
        return { tone: "idle", label: stopped, subtitle: stopped };
    }
    const text = t(w.installKind === "manual" ? "toolchainStatus.notDetected" : "toolchainStatus.notInstalled");
    return { tone: "idle", label: text, subtitle: text };
}

/** A port as typed; null when it is not a whole number from 1 to 65535. */
export function parsePort(raw: string): number | null {
    if (!/^\d{1,5}$/.test(raw.trim())) return null;
    const n = parseInt(raw, 10);
    return n >= 1 && n <= 65535 ? n : null;
}
