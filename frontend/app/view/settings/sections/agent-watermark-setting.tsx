// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Settings → Appearance → Agent watermark: the agent's name, faint, behind each agent pane (`agent:watermark`,
// docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md §4): off, subtle or strong.

import type { JSX } from "solid-js";
import { SegmentedControl, type SegmentedOption } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { settingsAtom } from "@/app/store/global";
import { type WatermarkLevel, WATERMARK_KEY, watermarkLevel } from "@/app/view/agent/watermark/watermark-tone";
import { SettingRow, set } from "../settings-controls";
import { settingEntry } from "../settings-model";

export const AGENT_WATERMARK_SETTING = settingEntry({
    id: "appearance.agent_watermark",
    labelKey: "settings.appearance.agentWatermark.label",
    descriptionKey: "settings.appearance.agentWatermark.description",
    section: "appearance",
    keywords: ["watermark", "wallpaper", "agent name", "background name", "pane identity", "tile", "demo", "recording", "agent:watermark"],
});

export function AgentWatermarkSetting(): JSX.Element {
    const options = (): SegmentedOption<WatermarkLevel>[] => [
        { value: "off", label: t("settings.appearance.agentWatermark.off") },
        { value: "subtle", label: t("settings.appearance.agentWatermark.subtle") },
        { value: "strong", label: t("settings.appearance.agentWatermark.strong") },
    ];
    return (
        <SettingRow
            settingKey={WATERMARK_KEY}
            id={AGENT_WATERMARK_SETTING.id}
            label={AGENT_WATERMARK_SETTING.label}
            description={AGENT_WATERMARK_SETTING.description}
            control={
                <SegmentedControl
                    ariaLabel={AGENT_WATERMARK_SETTING.label}
                    density="compact"
                    options={options()}
                    value={watermarkLevel((settingsAtom() ?? {})[WATERMARK_KEY])}
                    onChange={(level) => set(WATERMARK_KEY, level)}
                />
            }
        />
    );
}
