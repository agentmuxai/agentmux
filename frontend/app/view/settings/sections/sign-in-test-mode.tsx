// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Settings → Agents → Sign-in test mode: the switch that opens an agent's sign-in page in an AgentMux browser pane the
// agent owns, rather than in the person's own browser (`browser:signintestmode`). Off by default; it is for test
// accounts, so a test can sign in with nobody present. The rows show in developer mode, and while anything is set, so
// it can always be turned off.

import { createSignal, For, Show, type JSX } from "solid-js";

import { Button, CloseButton, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { devModeOn } from "@/app/store/dev-mode";
import { settingsAtom } from "@/app/store/global";
import "@/app/view/browser/browser-profiles.scss";
import { SettingRow, ToggleControl, set } from "../settings-controls";
import { settingEntry } from "../settings-model";

/** Whether the two rows are there: in developer mode, or while the mode is on or an agent is listed. */
export function signInTestModeShown(): boolean {
    const settings = settingsAtom() ?? ({} as Record<string, unknown>);
    return devModeOn() || settings["browser:signintestmode"] === true || driversOf(settings["browser:signintestdrivers"]).length > 0;
}

export const SIGN_IN_TEST_MODE_SETTING = settingEntry({
    id: "agents.sign_in_test_mode",
    labelKey: "settings.agents.signInTestMode.label",
    descriptionKey: "settings.agents.signInTestMode.description",
    section: "agents",
    groupKey: "settings.agents.group.signInTestMode",
    keywords: ["sign in", "login", "log in", "test", "test mode", "browser", "oauth", "harness", "browser:signintestmode"],
    when: signInTestModeShown,
});

export const SIGN_IN_TEST_DRIVERS_SETTING = settingEntry({
    id: "agents.sign_in_test_drivers",
    labelKey: "settings.agents.signInTestDrivers.label",
    descriptionKey: "settings.agents.signInTestDrivers.description",
    section: "agents",
    groupKey: "settings.agents.group.signInTestMode",
    keywords: ["sign in", "login", "test", "test mode", "driver", "drive", "take control", "tester", "agents", "browser:signintestdrivers"],
    when: signInTestModeShown,
});

/** The agent ids in a settings value, as the person wrote them (lowercased: ids are lowercase). */
export function driversOf(value: unknown): string[] {
    return Array.isArray(value) ? value.filter((x): x is string => typeof x === "string" && x.trim() !== "") : [];
}

/** The agents allowed to drive a test-mode pane without asking: each with a remove button, and a field to add one. */
function SignInTestDrivers(props: { drivers: string[] }): JSX.Element {
    const [draft, setDraft] = createSignal("");
    const add = () => {
        const agent = draft().trim().toLowerCase();
        if (!agent) return;
        setDraft("");
        if (!props.drivers.some((d) => d.toLowerCase() === agent)) set("browser:signintestdrivers", [...props.drivers, agent]);
    };
    const remove = (agent: string) => {
        const rest = props.drivers.filter((d) => d !== agent);
        set("browser:signintestdrivers", rest.length ? rest : null);
    };
    return (
        <div class="browser-keepawake">
            <Show when={props.drivers.length > 0}>
                <ul class="browser-keepawake-list" aria-label={SIGN_IN_TEST_DRIVERS_SETTING.label}>
                    <For each={props.drivers}>
                        {(agent) => (
                            <li class="browser-keepawake-site">
                                <span>{agent}</span>
                                <CloseButton size="sm" label={t("settings.agents.signInTestDrivers.remove", { agent })} onClick={() => remove(agent)} />
                            </li>
                        )}
                    </For>
                </ul>
            </Show>
            <div class="browser-profile-add">
                <TextInput
                    detached
                    aria-label={t("settings.agents.signInTestDrivers.input")}
                    placeholder={t("settings.agents.signInTestDrivers.input")}
                    value={draft()}
                    onInput={(e) => setDraft(e.currentTarget.value)}
                    onKeyDown={(e) => {
                        if (e.key === "Enter") add();
                    }}
                />
                <Button icon="plus" disabled={!draft().trim()} onClick={add}>
                    {t("settings.agents.signInTestDrivers.add")}
                </Button>
            </div>
        </div>
    );
}

export function SignInTestMode(): JSX.Element {
    const settings = () => settingsAtom() ?? ({} as Record<string, unknown>);
    return (
        <>
            <SettingRow
                settingKey="browser:signintestmode"
                id={SIGN_IN_TEST_MODE_SETTING.id}
                label={SIGN_IN_TEST_MODE_SETTING.label}
                description={SIGN_IN_TEST_MODE_SETTING.description}
                control={<ToggleControl checked={settings()["browser:signintestmode"] === true} onChange={(v) => set("browser:signintestmode", v)} />}
            />
            <SettingRow
                settingKey="browser:signintestdrivers"
                indent
                stacked
                id={SIGN_IN_TEST_DRIVERS_SETTING.id}
                label={SIGN_IN_TEST_DRIVERS_SETTING.label}
                description={SIGN_IN_TEST_DRIVERS_SETTING.description}
                control={<SignInTestDrivers drivers={driversOf(settings()["browser:signintestdrivers"])} />}
            />
        </>
    );
}
