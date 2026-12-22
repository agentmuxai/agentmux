// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Settings → Agents → Advanced → Instruction sets: the manager for what the code and the files call bundles, a reusable
// set of starting instructions and skills an agent takes at launch (docs/specs/SPEC_BUNDLES_BECOME_INSTRUCTION_SETS_IN_ADVANCED_2026_12_12.md).
// It is the same manager the Memory pane carried, moved here; nothing stored or sent changes.

import type { JSX } from "solid-js";

import { INSTRUCTION_SETS_ANCHOR } from "@/app/store/section-panes";
import { BundleManager } from "@/app/view/bundle/bundle-manager";
import { SettingRow } from "../settings-controls";
import { settingEntry } from "../settings-model";

export const INSTRUCTION_SETS_SETTING = settingEntry({
    id: INSTRUCTION_SETS_ANCHOR,
    labelKey: "settings.agents.instructionSets.label",
    descriptionKey: "settings.agents.instructionSets.description",
    section: "agents",
    groupKey: "settings.agents.group.advanced",
    keywords: ["instruction sets", "bundle", "bundles", "abf", "agentmux file", "import", "export", "skills", "instructions", "starting instructions"],
});

export function InstructionSets(): JSX.Element {
    return (
        <SettingRow
            id={INSTRUCTION_SETS_SETTING.id}
            label={INSTRUCTION_SETS_SETTING.label}
            description={INSTRUCTION_SETS_SETTING.description}
            stacked
            control={
                <div class="settings-instruction-sets" data-testid="settings-instruction-sets">
                    <BundleManager />
                </div>
            }
        />
    );
}
