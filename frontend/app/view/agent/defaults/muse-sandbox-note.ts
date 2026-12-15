// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What Muse Code's own sandbox needs from the person, said before they pick a Muse agent and not after its shell fails,
 * with whether administrator rights are needed. Muse runs the commands it writes inside a sandbox: on Windows that needs a
 * one-time setup that asks for administrator approval, on Linux Bubblewrap and user namespaces, and macOS has its own.
 */

import { isLinux, isWindows } from "@/util/platformutil";

/** One or two sentences for the platform: the step and whether it needs administrator rights. */
export function museSandboxNote(): string {
    if (isWindows()) {
        return "Muse runs commands in its own sandbox. On Windows that needs a one-time setup, `muse sandbox windows setup`, which asks for administrator approval (a UAC prompt).";
    }
    if (isLinux()) {
        return "Muse runs commands in its own sandbox. On Linux that needs Bubblewrap (bwrap) installed and user namespaces enabled; installing a package or changing that setting needs administrator rights (sudo), and most current distributions already have both.";
    }
    return "Muse runs commands in its own sandbox, which needs no extra step and no administrator rights on macOS.";
}

/** `text` with the platform's note added after it. */
export function withMuseSandboxNote(text: string): string {
    return `${text} ${museSandboxNote()}`;
}
