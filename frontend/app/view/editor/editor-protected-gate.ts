// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A tab restored with the pane whose file is in a folder macOS asks the person about (Desktop,
 * Documents, Downloads, iCloud Drive, a volume) is not read at launch: reading it would raise the
 * system prompt with nobody having asked. The model holds such a tab here; the pane shows a notice
 * and the person's Open releases it.
 */

import { createSignal } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { srvPlatform } from "@/app/store/srv-info";
import { askThroughCuts } from "./editor-connection";
import { loadConsentedFolders, macProtectedFolder, rememberConsentedFolder, type MacProtectedFolder } from "@/util/mac-protected-folders";

export class ProtectedFolderGate {
    /** Held tabs: tab id to the protected folder holding its file. */
    private held = createSignal<Record<string, MacProtectedFolder>>({});
    private home: Promise<string | null> | null = null;

    /** `onRelease` runs after the person's Open, to read the tab now. */
    constructor(private readonly onRelease: () => void) {}

    /** The folder tab `tabId` waits on, or `null`. Reactive. */
    folderOf(tabId: string): MacProtectedFolder | null {
        return this.held[0]()[tabId] ?? null;
    }

    /** The home folder, asked once of the host (names only: it reads nothing). */
    private homeFolder(): Promise<string | null> {
        this.home ??= (async () => {
            try {
                // Until it is answered: without the home folder, a file in a protected one would be read with no notice.
                return (await askThroughCuts(() => RpcApi.FsPlacesCommand(TabRpcClient, {}), () => true, Infinity)).home || null;
            } catch {
                return null;
            }
        })();
        return this.home;
    }

    /** Holds the tab when `filePath` is in a protected folder the person hasn't let AgentMux into in this
     *  release (a server on macOS only). Resolves whether it is held. */
    async holdIfProtected(tabId: string, filePath: string): Promise<boolean> {
        if (srvPlatform() !== "darwin") return false;
        const hit = await this.notLetIn(filePath);
        if (!hit) return false;
        this.held[1]((m) => ({ ...m, [tabId]: hit }));
        return true;
    }

    /** The protected folder holding `filePath`, if the person hasn't let AgentMux into it in this release. */
    private async notLetIn(filePath: string): Promise<MacProtectedFolder | null> {
        const home = await this.homeFolder();
        const hit = home ? macProtectedFolder(filePath, home) : null;
        return hit && !loadConsentedFolders().has(hit.root) ? hit : null;
    }

    /** Whether reading `filePath` now would raise the system prompt. */
    async wouldAsk(filePath: string): Promise<boolean> {
        return srvPlatform() === "darwin" && (await this.notLetIn(filePath)) !== null;
    }

    /** The person's Open: remember the folder and let the tab be read. */
    release(tabId: string): void {
        const hit = this.folderOf(tabId);
        if (!hit) return;
        rememberConsentedFolder(hit.root);
        this.held[1]((m) => Object.fromEntries(Object.entries(m).filter(([id]) => id !== tabId)));
        this.onRelease();
    }
}

/** The name of the protected folder the pane's active tab waits on, or `null`. Reactive. */
export function gatedPlaceOf(model: { gate: ProtectedFolderGate; activeIdAtom: () => string | null }): string | null {
    return model.gate.folderOf(model.activeIdAtom() ?? "")?.label ?? null;
}
