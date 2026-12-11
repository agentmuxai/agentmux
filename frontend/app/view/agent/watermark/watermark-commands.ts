// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Agent watermark: Off / Subtle / Strong" in the command palette: the same setting as Settings → Appearance
 * (`agent:watermark`), for the person who is about to record a demo (docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md §4).
 * They are offered everywhere, since the setting is the app's and not a pane's.
 */

import { t } from "@/app/i18n/i18n";
import { commandRegistry } from "@/app/store/command-registry";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { type WatermarkLevel, WATERMARK_KEY, WATERMARK_LEVELS } from "./watermark-tone";

const LABEL: Record<WatermarkLevel, () => string> = {
    off: () => t("settings.appearance.agentWatermark.off"),
    subtle: () => t("settings.appearance.agentWatermark.subtle"),
    strong: () => t("settings.appearance.agentWatermark.strong"),
};

export function registerWatermarkCommands(): () => void {
    const offs = WATERMARK_LEVELS.map((level) =>
        commandRegistry.register({
            id: `agent:watermark:${level}`,
            get label() { return t("watermarkCommand.label", { level: LABEL[level]() }); },
            category: "Agent",
            icon: "image",
            keywords: "watermark wallpaper agent name background pane identity demo recording presentation",
            execute: () => void RpcApi.SetConfigCommand(TabRpcClient, { [WATERMARK_KEY]: level } as never),
        }),
    );
    return () => offs.forEach((off) => off());
}
