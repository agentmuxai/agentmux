// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Sysinfo module barrel — its native pane tab manifest (and the model).

import type { PaneTabManifest } from "@/app/store/pane-tab-registry";
import { remoteOf, remoteTabIcon, remoteTabName } from "@/app/block/pane-tab-remote";
import { t } from "@/app/i18n/i18n";
import { plotTypeOf, SysinfoViewModel, viewNameOf } from "./sysinfo-model";
import { toAreaChoice } from "./sysinfo-overview-data";
import { SysinfoView } from "./sysinfo-view";

/**
 * Sysinfo as a native pane tab (Pane Tab contract Phase 2c). "cpuplot" is its
 * legacy twin: the same view under an older `meta.view` name.
 */
export function sysinfoPaneTab(view: "sysinfo" | "cpuplot"): PaneTabManifest {
    return {
        apiVersion: 1,
        view,
        get label() {
            return t("tower.panes.view.sysinfo");
        },
        icon: "chart-line",
        ...(view === "sysinfo" ? { defaultColor: "magenta" } : { legacyOf: "sysinfo" }),
        // Its text zooms with the shared pane zoom (keys, Ctrl+scroll, all panes); its
        // charts don't (sysinfo-plot.tsx). 11px: the charts' titles.
        capabilities: { connection: true, noPadding: true, paneZoom: { baseFontSize: 11 } },
        // On a remote machine the pill says which ("CPU · devbox", the
        // remote's icon); on this one it keeps the plot type from liveTitle.
        tab: {
            label: ({ meta }) => {
                const remote = remoteOf(meta);
                if (!remote) return undefined;
                // Named as the pane's own title is (viewNameOf), from its meta.
                const name = viewNameOf(plotTypeOf(meta), toAreaChoice(meta?.["sysinfo:focus"]));
                return `${name} · ${remoteTabName(remote)}`;
            },
            icon: ({ meta }) => {
                const remote = remoteOf(meta);
                return remote ? remoteTabIcon(remote) : undefined;
            },
        },
        create: (ctx) => {
            const model = new SysinfoViewModel(ctx, view);
            return {
                component: () => <SysinfoView model={model} blockId={ctx.blockId} />,
                // The plot type ("CPU", "Mem", …) names the pane.
                liveTitle: () => ({ text: model.viewName() }),
                settingsMenu: () => model.getSettingsMenuItems(),
                contextMenu: () => model.getBodyContextMenuItems(),
            };
        },
    };
}
