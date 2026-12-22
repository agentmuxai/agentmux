// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Srv's notifications, shown by a host that presents them itself (`AppApi.systemNotifications`, AgentMux Web). Srv has
 * already applied the person's settings (which events, when, quiet hours, preview), so what arrives is shown.
 */

import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

/** Show what srv publishes; a click tells srv and `activate`s the notification's pane. Returns the unsubscribe. */
export function showNotificationsThroughHost(host: SystemNotificationsHostApi, activate: (blockId: string) => void): () => void {
    const shown = onMuxEvent(WpsEvent.Notification, (n) => {
        const body = [n.body, n.summary].filter(Boolean).join("\n");
        host.show({ tag: n.tag, title: n.title, body }, () => {
            RpcApi.NotifyAckCommand(TabRpcClient, { id: n.id, clicked: true }).catch(() => {});
            if (n.block_id) activate(n.block_id);
        });
    });
    const retracted = onMuxEvent(WpsEvent.NotificationRetract, (r) => host.close(r.tag));
    return () => {
        shown();
        retracted();
    };
}
