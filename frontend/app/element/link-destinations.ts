// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Where a link to something inside AgentMux goes (link-target.ts says which kind it is): a local file in the
 * Editor (a tab of the one on screen, else a new pane), a folder in Files, a task on the Kanban. Loaded on
 * the first such click, so a page with only web links never pulls in the Editor and the Kanban.
 */

import { atoms, pushNotification } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { openInEditorPaneOnScreen } from "@/app/util/editor-open";
import { showOpenedPane } from "@/app/util/show-opened-pane";
import type { MediaOwner } from "./local-media";
import { openMessageFile } from "./open-message-file";
import { openKanbanTask } from "@/app/util/open-kanban-task";
import { t } from "@/app/i18n/i18n";

/** Whether `path` is a folder: it says so (a trailing slash), or listing one entry of it works. A listing
 *  that fails says why in its `error` (it does not throw): a file ("not a directory") and something that is
 *  not there are not folders; a folder AgentMux may not read is, and Files says why it can't show it. */
async function isFolder(path: string): Promise<boolean> {
    if (/[\\/]$/.test(path)) return true;
    try {
        const listing = await RpcApi.FsListCommand(TabRpcClient, { path, limit: 1 }, {});
        const kind = listing?.error?.kind;
        return !kind || kind === "permission_denied" || kind === "os_blocked";
    } catch {
        return false;
    }
}

/** Whether `path` is in a folder a container agent can write. The agent can change such a folder while a
 *  window reads it, so srv opens what is in it: a file as a read-only copy, a folder in a Files pane
 *  confined to it. */
async function inAgentFolder(path: string): Promise<boolean> {
    try {
        return (await RpcApi.FsAgentFolderCommand(TabRpcClient, { path }, {}))?.agent_folder === true;
    } catch {
        return false;
    }
}

/** A file in the Editor (at `line`), a folder in Files; `floating` is a window of its own. A path in a container
 *  agent's folder is never given to the Editor on screen, which would read it: srv opens it, or says why not. */
export async function openPathLink(path: string, opts: { floating?: boolean; owner?: MediaOwner; line?: number } = {}): Promise<void> {
    // From a container agent: nothing here reads the path.
    if (opts.owner?.confined) {
        openMessageFile(path, opts.owner.blockId, { floating: opts.floating, line: opts.line });
        return;
    }
    const tab_id = atoms.activeTabId();
    const open = { file: path, from_link: true, ...(opts.floating ? { floating: true } : {}) };
    const agents = await inAgentFolder(path);
    try {
        if (await isFolder(path)) {
            const files = await RpcApi.PaneOpenCommand(TabRpcClient, { view: "files", tab_id, ...open }, {});
            if (!opts.floating) await showOpenedPane(files);
            return;
        }
        if (!agents && !opts.floating && (await openInEditorPaneOnScreen(path, { line: opts.line }))) return;
        const opened = await RpcApi.PaneOpenCommand(TabRpcClient, { view: "editor", tab_id, ...open, ...(opts.line ? { line: opts.line } : {}) }, {});
        if (!opts.floating) await showOpenedPane(opened);
    } catch (err) {
        if (agents) {
            pushNotification({
                icon: "fa-triangle-exclamation",
                title: t("openFailed.link"),
                message: err instanceof Error ? err.message : String(err),
                timestamp: new Date().toISOString(),
                type: "info",
                expiration: Date.now() + 10000,
            });
            // Said already: the caller doesn't say it a second time.
            if (err && typeof err === "object") (err as { told?: boolean }).told = true;
        }
        throw err;
    }
}

/** The Kanban (the one open, else a new one) with task #`num`'s card open, on `board` when one is named; with
 *  `floating`, a new Kanban in a window of its own. */
export function openTaskLink(num: number, opts: { floating?: boolean; board?: string } = {}): Promise<string | undefined> {
    const { board, ...how } = opts;
    return openKanbanTask({ number: num, ...(board ? { board } : {}) }, how);
}

/** A web page in a browser pane of its own window. */
export async function openWebLinkFloating(url: string): Promise<void> {
    await RpcApi.PaneOpenCommand(TabRpcClient, { view: "browser", url, tab_id: atoms.activeTabId(), floating: true }, {});
}
