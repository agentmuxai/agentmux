// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What waits on the person, for one widget pane: followed only for a widget that was granted `waiting:read`. The live half
 * (widget-waiting-live.ts) is loaded on its own: it brings in the status bar's summary, which most widgets never need.
 */

import type { WidgetPackageInfo } from "@/app/store/rpc-api/widgets";
import type { BridgeHost } from "./widget-bridge";

/** `changed` is called after each change the widget could see, until `end`. */
export function waitingFeed(pkg: WidgetPackageInfo, changed: () => void): Required<Pick<BridgeHost, "waiting">> & { end: () => void } {
    let ended = false;
    const live = pkg.granted.includes("waiting:read")
        ? import("./widget-waiting-live").then((m) => (ended ? null : m.followWaiting(changed)))
        : null;
    return {
        waiting: async () => {
            const feed = await live;
            return ended ? null : feed;
        },
        end: () => {
            ended = true;
            void live?.then((feed) => feed?.dispose()).catch(() => {});
        },
    };
}
