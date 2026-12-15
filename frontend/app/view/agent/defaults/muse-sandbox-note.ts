// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What Muse Code's own sandbox needs from the person, said before they pick a Muse agent and not after its shell fails,
 * with whether administrator rights are needed. Muse runs the commands it writes inside a sandbox: on Windows that needs a
 * one-time setup that asks for administrator approval, on Linux Bubblewrap and user namespaces, and macOS has its own.
 */

import { t } from "@/app/i18n/i18n";
import { isLinux, isWindows } from "@/util/platformutil";

/** One or two sentences for the platform: the step and whether it needs administrator rights. */
export function museSandboxNote(): string {
    if (isWindows()) {
        return t("museSandbox.note.windows");
    }
    if (isLinux()) {
        return t("museSandbox.note.linux");
    }
    return t("museSandbox.note.macos");
}

/** `text` with the platform's note added after it. */
export function withMuseSandboxNote(text: string): string {
    return `${text} ${museSandboxNote()}`;
}
