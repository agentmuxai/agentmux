// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A click on a file or folder named in a container agent's message (an inline picture or video, a card for
 * one too big to show inline, or a link to a path): srv opens it, from the agent's own folders and as a read-only copy, and refuses a path anywhere
 * else with the reason. The path is never handed to the Editor here: this computer would read it as the person.
 * `message_of` names the agent's pane, which tells srv whose folders the path may lead into. srv decides by that
 * pane's runtime; the caller's "confined" flag only picks this route. With no pane to name there is no route: nothing is
 * opened. A pane the app calls confined that srv finds is not a container agent's (one on a connection, say) is opened
 * by srv as written, which is what an agent that runs as the person is.
 */

import { atoms, pushNotification } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { showOpenedPane } from "@/app/util/show-opened-pane";
import { fireAndForget } from "@/util/util";
import { t } from "@/app/i18n/i18n";

const NOTICE_MS = 10_000;

export function openMessageFile(path: string, blockId: string | undefined, opts: { floating?: boolean; line?: number } = {}): void {
    if (!blockId) {
        notify(t("openMessageFile.noPane"));
        return;
    }
    fireAndForget(async () => {
        try {
            const opened = await RpcApi.PaneOpenCommand(TabRpcClient, { view: "editor", file: path, message_of: blockId, tab_id: atoms.activeTabId(), ...(opts.floating ? { floating: true } : {}), ...(opts.line ? { line: opts.line } : {}) }, {});
            if (!opts.floating) await showOpenedPane(opened);
        } catch (err) {
            notify(err instanceof Error ? err.message : String(err));
        }
    });
}

function notify(message: string): void {
    pushNotification({
        icon: "fa-triangle-exclamation",
        title: t("openMessageFile.failed"),
        message,
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + NOTICE_MS,
    });
}
