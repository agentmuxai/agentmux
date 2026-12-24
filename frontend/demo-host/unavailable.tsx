// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PaneTabInstance, PaneTabManifest } from "@/app/store/pane-tab-registry";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
import { DEMO_UNAVAILABLE_NOTE, DEMO_UNAVAILABLE_TEXT, DEMO_UNAVAILABLE_VIEW } from "./demo-views";

function UnavailableView(): any {
    return (
        <div
            data-demo-unavailable="true"
            style={{
                padding: "24px",
                display: "flex",
                "flex-direction": "column",
                gap: "6px",
                "font-size": "14px",
                "line-height": "1.45",
            }}
        >
            <p style={{ margin: "0", "font-weight": "600" }}>{DEMO_UNAVAILABLE_TEXT}</p>
            <p style={{ margin: "0", opacity: "0.75" }}>{DEMO_UNAVAILABLE_NOTE}</p>
        </div>
    );
}

const manifest: PaneTabManifest = {
    apiVersion: 1,
    view: DEMO_UNAVAILABLE_VIEW,
    label: "Not in the demo",
    icon: "circle-info",
    create(): PaneTabInstance {
        return {
            component: () => UnavailableView(),
            liveTitle: () => ({ text: DEMO_UNAVAILABLE_TEXT }),
        };
    },
};

let registered = false;

/** Register the plain fallback pane once, for a view the demo leaves out. */
export function registerDemoUnavailableView(): void {
    if (registered) return;
    registered = true;
    try {
        registerPaneTab(manifest);
    } catch {
        // Another boot in the same page already registered it; the pane still opens.
    }
}
