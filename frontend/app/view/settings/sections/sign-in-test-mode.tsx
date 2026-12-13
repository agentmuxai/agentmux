// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Settings → Agents → Sign-in test mode: the switch that opens an agent's sign-in page in an AgentMux browser pane the
// agent owns, rather than in the person's own browser (`browser:signintestmode`). Off by default; it is for test
// accounts, so a test can sign in with nobody present.

import type { JSX } from "solid-js";

import { settingsAtom } from "@/app/store/global";
import { SettingRow, ToggleControl, set } from "../settings-controls";
import { settingEntry } from "../settings-model";

export const SIGN_IN_TEST_MODE_SETTING = settingEntry({
    id: "agents.sign_in_test_mode",
    labelKey: "settings.agents.signInTestMode.label",
    descriptionKey: "settings.agents.signInTestMode.description",
    section: "agents",
    groupKey: "settings.agents.group.signInTestMode",
    keywords: ["sign in", "login", "log in", "test", "test mode", "browser", "oauth", "harness", "browser:signintestmode"],
});

export function SignInTestMode(): JSX.Element {
    const settings = () => settingsAtom() ?? ({} as Record<string, unknown>);
    return (
        <SettingRow
            settingKey="browser:signintestmode"
            id={SIGN_IN_TEST_MODE_SETTING.id}
            label={SIGN_IN_TEST_MODE_SETTING.label}
            description={SIGN_IN_TEST_MODE_SETTING.description}
            control={<ToggleControl checked={settings()["browser:signintestmode"] === true} onChange={(v) => set("browser:signintestmode", v)} />}
        />
    );
}
