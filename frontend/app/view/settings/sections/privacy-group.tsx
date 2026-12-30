// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { SegmentedControl } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { settingsAtom } from "@/app/store/global";
import { For, type JSX } from "solid-js";

import { SectionHeader, set, SettingRow } from "../settings-controls";
import "./privacy-group.scss";
import { PRIVACY_LEVELS, PRIVACY_SUBJECTS, privacyShown, type PrivacyLevel } from "./privacy-settings";

const s = () => settingsAtom() ?? ({} as any);

/**
 * Privacy level: how far each model route and each harness or CLI sign-in is trusted with the person's material. One
 * row each, three choices. Choosing the level a row has by default clears the setting, so the row follows the default
 * again, except for a harness that, unset, takes its route's level (Pi, OpenCode, Hermes): its choice is stored, so the
 * level shown is the one it gets on a route. An agent takes the lower of its provider's and its route's level, at its
 * next start.
 */
export function PrivacyGroup(): JSX.Element {
    const label = (l: PrivacyLevel): string =>
        l === "limited"
            ? t("settings.advanced.privacy.level.limited")
            : l === "trusted"
              ? t("settings.advanced.privacy.level.trusted")
              : t("settings.advanced.privacy.level.private");
    return (
        <>
            <SectionHeader label={t("settings.advanced.group.privacy")} />
            <For each={PRIVACY_SUBJECTS}>
                {(subject) => (
                    <SettingRow
                        id={subject.entry.id}
                        settingKey={subject.key}
                        label={subject.entry.label}
                        description={subject.entry.description}
                        control={
                            <SegmentedControl
                                class="privacy-level"
                                ariaLabel={subject.entry.label}
                                value={privacyShown(s()[subject.key], subject.defaultLevel)}
                                options={PRIVACY_LEVELS.map((l) => ({ value: l, label: label(l) }))}
                                onChange={(v) => set(subject.key, v === subject.defaultLevel && !subject.storesDefault ? null : v)}
                            />
                        }
                    />
                )}
            </For>
        </>
    );
}
