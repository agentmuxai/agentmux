// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Toolchain pane's instance, loaded with the first one (toolchain.tsx).

import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { ToolchainView } from "./toolchain-view";
import { t } from "@/app/i18n/i18n";

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    return {
        component: () => <ToolchainView zoom={() => paneZoom(ctx.blockId, ctx.meta())} />,
        liveTitle: () => ({ text: t("toolchain.title") }),
    };
}
