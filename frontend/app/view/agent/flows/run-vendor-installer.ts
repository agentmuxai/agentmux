// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Run a vendor's own installer for a CLI AgentMux doesn't install itself (Antigravity CLI), at the person's click and where they
 * can read it: an ordinary terminal pane that runs the vendor's command, shown beside the panel. AgentMux does not fetch, pin or
 * keep the vendor's file; the vendor's script does that, and the person sees what it prints. Only a provider that sets
 * `vendorInstallerRunnable` gets the button.
 */

import { createNewPaneBlock } from "@/app/store/block-layout-actions";
import { atoms } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { pushNotification } from "@/app/store/flash-notifications";
import { t } from "@/app/i18n/i18n";
import { currentPlatform } from "@/app/store/toolchain-catalog";
import type { ProviderDefinition } from "../providers/types";

type Platform = ReturnType<typeof currentPlatform>;

/** The vendor's command for this platform, or "" when the provider has none or may not be run by AgentMux. */
export function runnableVendorCommand(provider: ProviderDefinition | undefined, platform: Platform): string {
    if (!provider?.vendorInstallerRunnable) return "";
    return (platform === "windows" ? provider.windowsInstallCommand : provider.unixInstallCommand) ?? "";
}

/** How long the pane stays after the installer ends, to read what it printed. */
const READ_MS = 60_000;

/**
 * The terminal pane's metadata: the system shell running the vendor's command as written. It does not run on start: the
 * click starts it once, so nothing that rebuilds the pane later (a reload, a backend restart) runs the remote script
 * again. The pane closes a minute after the installer ends.
 */
export function vendorInstallerMeta(command: string, platform: Platform, title: string): Record<string, unknown> {
    const shell =
        platform === "windows"
            ? { cmd: "powershell.exe", args: ["-NoProfile", "-Command", command] }
            : { cmd: "/bin/sh", args: ["-c", command] };
    return {
        view: "term",
        controller: "cmd",
        cmd: shell.cmd,
        "cmd:args": shell.args,
        "cmd:interactive": true,
        "cmd:runonstart": false,
        "cmd:closeonexit": true,
        "cmd:closeonexitdelay": READ_MS,
        "frame:title": title,
    };
}

/** Open the terminal pane running `provider`'s installer. False when there is nothing it may run, or the pane did not open
 *  or start. */
export async function runVendorInstaller(provider: ProviderDefinition | undefined): Promise<boolean> {
    const platform = currentPlatform();
    const command = runnableVendorCommand(provider, platform);
    if (!provider || !command) return false;
    try {
        const blockid = await createNewPaneBlock({ meta: vendorInstallerMeta(command, platform, provider.displayName) });
        // The one start: forced, past the pane's own "not on start".
        await RpcApi.ControllerResyncCommand(TabRpcClient, { tabid: atoms.staticTabId(), blockid, forcerestart: true });
        return true;
    } catch (e) {
        pushNotification({
            icon: "fa-triangle-exclamation",
            title: t("createPanel.install.vendorRunFailed", { name: provider.displayName }),
            message: e instanceof Error ? e.message : String(e),
            timestamp: new Date().toISOString(),
            type: "error",
            expiration: Date.now() + 30_000,
        });
        return false;
    }
}
