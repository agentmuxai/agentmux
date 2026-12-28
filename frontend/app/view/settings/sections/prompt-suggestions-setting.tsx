// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Settings → Agents → Suggestions: the switch for the composer's suggested next message
// (`agent:promptsuggestions`). On unless the person turns it off.

import type { JSX } from "solid-js";

import { settingsAtom } from "@/app/store/global";
import { SettingRow, ToggleControl, set } from "../settings-controls";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";

export const PROMPT_SUGGESTIONS_SETTING: SettingsIndexEntry = settingEntry({
    id: "agents.prompt_suggestions",
    labelKey: "settings.agents.promptSuggestions.label",
    descriptionKey: "settings.agents.promptSuggestions.description",
    section: "agents",
    groupKey: "settings.agents.group.suggestions",
    keywords: ["suggestion", "ghost text", "next message", "composer", "agent:promptsuggestions"],
});

export function PromptSuggestions(): JSX.Element {
    const on = () => settingsAtom()?.["agent:promptsuggestions"] !== false;
    return (
        <SettingRow
            settingKey="agent:promptsuggestions"
            id={PROMPT_SUGGESTIONS_SETTING.id}
            label={PROMPT_SUGGESTIONS_SETTING.label}
            description={PROMPT_SUGGESTIONS_SETTING.description}
            control={<ToggleControl checked={on()} onChange={(v) => set("agent:promptsuggestions", v)} />}
        />
    );
}
