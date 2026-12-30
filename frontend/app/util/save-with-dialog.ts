// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Saving a file from the desktop app. AgentMux's own windows have no download handler, so a download link there
 * saves nothing and says nothing. A browser downloads as usual: callers ask `hostHas("nativeDialogs")` first.
 */

import { t } from "@/app/i18n/i18n";
import { pushNotification } from "@/app/store/flash-notifications";

function say(type: "info" | "error", title: string, message: string): void {
    pushNotification({
        icon: type === "error" ? "fa-circle-exclamation" : "fa-download",
        title,
        message,
        timestamp: new Date().toISOString(),
        type,
        expiration: Date.now() + 8000,
    });
}

/**
 * Asks where with the window's save dialog, has `write` put the file there, and says where it went or why not.
 * True once it is written; false when the dialog was closed or something failed.
 */
export async function saveWithDialog(name: string, write: (path: string) => Promise<unknown>): Promise<boolean> {
    try {
        const path = await window.api.showSaveFileDialog(name);
        if (!path) return false;
        await write(path);
        say("info", t("save.doneTitle"), t("save.done", { path }));
        return true;
    } catch (e) {
        say("error", t("save.failedTitle", { name }), e instanceof Error ? e.message : String(e));
        return false;
    }
}
