// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Agents: what concerns the agents themselves rather than a pane: whether they may
// drive desktop apps (desktop-driving.tsx), whether starting agents shows a card (start-agents.tsx), whether an agent's browsers float (float-browsers.tsx), whether a sign-in opens in the agent's own browser pane (sign-in-test-mode.tsx), what an agent pane shows by default (agent-view-setting.tsx), and their ids: forks whose id an older
// build chained, and updating them (fork-slug-migration.tsx). Under Advanced: the instruction sets (instruction-sets.tsx).

import { t } from "@/app/i18n/i18n";
import type { JSX } from "solid-js";

import { SectionHeader } from "../settings-controls";
import { AGENT_VIEW_SETTING, AgentViewSetting } from "./agent-view-setting";
import { DEBUG_ATTACH_SETTING, DebugAttach } from "./debug-attach-setting";
import { DESKTOP_DRIVING_SETTING, DesktopDriving } from "./desktop-driving";
import { FLOAT_BROWSERS_SETTING, FloatBrowsers } from "./float-browsers";
import { FORK_SLUG_SETTING, ForkSlugMigration } from "./fork-slug-migration";
import { INSTRUCTION_SETS_SETTING, InstructionSets } from "./instruction-sets";
import { SIGN_IN_TEST_DRIVERS_SETTING, SIGN_IN_TEST_MODE_SETTING, SignInTestMode } from "./sign-in-test-mode";
import { PROMPT_SUGGESTIONS_SETTING, PromptSuggestions } from "./prompt-suggestions-setting";
import { START_AGENTS_SETTING, StartAgents } from "./start-agents";

// ── Search index — see appearance-section.tsx's header comment for the pattern. ──

export const AGENTS_SETTINGS = {
    desktopDriving: DESKTOP_DRIVING_SETTING,
    debugAttach: DEBUG_ATTACH_SETTING,
    startAgents: START_AGENTS_SETTING,
    promptSuggestions: PROMPT_SUGGESTIONS_SETTING,
    floatBrowsers: FLOAT_BROWSERS_SETTING,
    signInTestMode: SIGN_IN_TEST_MODE_SETTING,
    signInTestDrivers: SIGN_IN_TEST_DRIVERS_SETTING,
    agentView: AGENT_VIEW_SETTING,
    outdatedIds: FORK_SLUG_SETTING,
    instructionSets: INSTRUCTION_SETS_SETTING,
};

export function AgentsSection(): JSX.Element {
    return (
        <div class="settings-section-body">
            <SectionHeader label={t("settings.agents.group.desktopDriving")} />
            <DesktopDriving />
            <SectionHeader label={t("settings.agents.group.debugAttach")} />
            <DebugAttach />
            <SectionHeader label={t("settings.agents.group.startingAgents")} />
            <StartAgents />
            <SectionHeader label={t("settings.agents.group.suggestions")} />
            <PromptSuggestions />
            <SectionHeader label={t("settings.agents.group.browserWindows")} />
            <FloatBrowsers />
            <SectionHeader label={t("settings.agents.group.signInTestMode")} />
            <SignInTestMode />
            <SectionHeader label={t("settings.agents.group.agentView")} />
            <AgentViewSetting />
            <SectionHeader label={t("settings.agents.group.agentIds")} />
            <ForkSlugMigration />
            <SectionHeader label={t("settings.agents.group.advanced")} />
            <InstructionSets />
        </div>
    );
}
