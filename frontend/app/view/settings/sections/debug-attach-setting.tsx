// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Settings → Agents → Debug attach: the switch for the `Debug` tool (`debug:attach:enabled`,
// docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md §7). On by default; turning it off refuses every attach and ends the
// ones running (srv reads it each time). The agents that may not attach, one by one, are `debug:attach:blocked` in settings.json.

import type { JSX } from "solid-js";

import { settingsAtom } from "@/app/store/global";
import { SettingRow, ToggleControl, set } from "../settings-controls";
import { settingEntry } from "../settings-model";

export const DEBUG_ATTACH_SETTING = settingEntry({
    id: "agents.debug_attach",
    labelKey: "settings.agents.debugAttach.label",
    descriptionKey: "settings.agents.debugAttach.description",
    section: "agents",
    groupKey: "settings.agents.group.debugAttach",
    keywords: ["debug", "attach", "performance", "profile", "observe", "live instance", "timings", "debug:attach:enabled", "debug:attach:blocked"],
});

export function DebugAttach(): JSX.Element {
    const settings = () => settingsAtom() ?? ({} as Record<string, unknown>);
    return (
        <SettingRow
            settingKey="debug:attach:enabled"
            id={DEBUG_ATTACH_SETTING.id}
            label={DEBUG_ATTACH_SETTING.label}
            description={DEBUG_ATTACH_SETTING.description}
            control={<ToggleControl checked={settings()["debug:attach:enabled"] !== false} onChange={(v) => set("debug:attach:enabled", v)} />}
        />
    );
}
