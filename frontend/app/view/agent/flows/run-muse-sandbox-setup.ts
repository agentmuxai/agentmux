// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Run Muse Code's one-time Windows sandbox setup (`muse sandbox windows setup`) at the person's click, in an ordinary
 * terminal pane beside the panel where they can read what it prints. The setup asks Windows for administrator approval
 * itself (a UAC prompt), which is why it never runs without a click. It is the pinned Muse binary AgentMux installed,
 * found the way every other action on a provider's CLI finds it.
 */

import { createNewPaneBlock } from "@/app/store/block-layout-actions";
import { pushNotification } from "@/app/store/flash-notifications";
import { t } from "@/app/i18n/i18n";
import { PROVIDERS } from "../providers/catalog";
import { resolveProviderCli } from "./login-and-confirm";

/** How long the pane stays after the setup ends, to read what it printed. */
const READ_MS = 60_000;

/** The terminal pane's metadata: Muse's own binary, run as written. Closed after a minute, so a saved pane never runs it again unasked. */
export function museSandboxSetupMeta(cliPath: string, title: string): Record<string, unknown> {
    return {
        view: "term",
        controller: "cmd",
        cmd: cliPath,
        "cmd:args": ["sandbox", "windows", "setup"],
        "cmd:interactive": true,
        "cmd:runonstart": true,
        "cmd:closeonexit": true,
        "cmd:closeonexitdelay": READ_MS,
        "frame:title": title,
    };
}

/** Open the terminal pane running the setup. False when Muse's CLI was not found or the pane did not open. */
export async function runMuseSandboxSetup(): Promise<boolean> {
    const muse = PROVIDERS["muse"];
    if (!muse) return false;
    try {
        const { cli_path } = await resolveProviderCli(muse, "");
        await createNewPaneBlock({ meta: museSandboxSetupMeta(cli_path, t("museSandbox.paneTitle")) });
        return true;
    } catch (e) {
        pushNotification({
            icon: "fa-triangle-exclamation",
            title: t("museSandbox.runFailed"),
            message: e instanceof Error ? e.message : String(e),
            timestamp: new Date().toISOString(),
            type: "error",
            expiration: Date.now() + 30_000,
        });
        return false;
    }
}
