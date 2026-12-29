// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A setting changed from outside the Settings page. srv writes nothing while settings.json has a mistake in it
 * (`UpdateError`, crates/common/src/settings_file.rs); the person is told, with the line to fix.
 */

import { t } from "@/app/i18n/i18n";
import { sayActionFailed } from "@/app/notification/action-failed";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

/** Writes `values`. A refusal is shown and then thrown on, for a caller that does more after a write. */
export async function saveSettings(values: Record<string, unknown>): Promise<void> {
    try {
        await RpcApi.SetConfigCommand(TabRpcClient, values as SettingsType);
    } catch (e) {
        // Without the command's name srv puts in front: it means nothing to the person.
        const reason = (e instanceof Error ? e.message : String(e)).replace(/^setconfig write: /, "");
        sayActionFailed(t("settingNotSaved.title"), reason);
        throw e;
    }
}
