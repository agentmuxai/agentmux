// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Settings writes. srv writes nothing while settings.json has a mistake in it (`UpdateError`,
 * crates/common/src/settings_file.rs); the person is told, with the line to fix.
 */

import { t } from "@/app/i18n/i18n";
import { sayActionFailed } from "@/app/notification/action-failed";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

/** Writes `values`, for a caller that shows a refusal in place, as the Settings page does. */
export async function writeSettings(values: Record<string, unknown>): Promise<void> {
    try {
        await RpcApi.SetConfigCommand(TabRpcClient, values as SettingsType);
    } catch (e) {
        // Without the command's name srv puts in front: it means nothing to the person.
        throw new Error((e instanceof Error ? e.message : String(e)).replace(/^setconfig write: /, ""));
    }
}

/** Writes `values` from anywhere else: a refusal is shown as a notice, then thrown on for a caller that does more. */
export async function saveSettings(values: Record<string, unknown>): Promise<void> {
    try {
        await writeSettings(values);
    } catch (e) {
        sayActionFailed(t("settingNotSaved.title"), e);
        throw e;
    }
}
