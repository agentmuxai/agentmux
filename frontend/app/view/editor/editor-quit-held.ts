// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A Quit that left AgentMux open, with files unsaved and no dialog to ask with (the launcher's quit_ask.rs). Nobody saw
 * a question, so each window holding unsaved files comes forward and says why.
 */

import { t } from "@/app/i18n/i18n";
import { getApi, pushNotification } from "@/store/global";
import { isLinux } from "@/util/platformutil";
import { unsavedBlocks } from "./editor-unsaved";

export function watchQuitHeld(windowLabel: string): void {
    // The host's event, not srv's (cef `launcher_ipc`, on `Command::QuitHeld`).
    void getApi().listen("quit:held", () => {
        if (unsavedBlocks().length === 0) return;
        void getApi().focusWindow(windowLabel);
        pushNotification({
            id: "quit-held",
            persistent: true,
            icon: "triangle-exclamation",
            title: t("editor.quitHeld.title"),
            message: t(isLinux() ? "editor.quitHeld.messageLinux" : "editor.quitHeld.message"),
            timestamp: new Date().toISOString(),
            type: "warning",
        });
    });
}
