// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Security: the state of the protections around credentials, said plainly. AgentMux's own
// secrets are sealed with the Vault key; a provider CLI keeps its sign-in where its own tool
// keeps it, and the disk's encryption is what protects that. Read from the server, no elevation
// and no prompt; when it is off, this is the quiet notice that says so.

import type { JSX } from "solid-js";

import { DiskEncryptionNotice } from "@/app/element/disk-encryption-notice";
import { t } from "@/app/i18n/i18n";

import { SectionHeader, SettingRow } from "../settings-controls";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";

/** The section's searchable rows (the disk-encryption state is read, not written). */
export const SECURITY_SETTINGS: Record<string, SettingsIndexEntry> = {
    diskEncryption: settingEntry({
        id: "security.disk_encryption",
        section: "security",
        labelKey: "settings.security.diskEncryption",
        descriptionKey: "settings.security.diskEncryption.description",
        keywords: ["disk encryption", "bitlocker", "filevault", "luks", "full disk encryption", "sign-ins", "encrypted disk"],
    }),
};

export function SecuritySection(): JSX.Element {
    return (
        <div class="settings-section-body">
            <SectionHeader label={t("settings.security.group.credentials")} />
            <SettingRow
                id={SECURITY_SETTINGS.diskEncryption.id}
                label={SECURITY_SETTINGS.diskEncryption.label}
                description={SECURITY_SETTINGS.diskEncryption.description}
                stacked
                control={<DiskEncryptionNotice />}
            />
        </div>
    );
}
