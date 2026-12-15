// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a person is told before Gmail's Google screen. Gmail runs on a client Google has not reviewed yet, so Google
// shows "Google hasn't verified this app" and lets only the first 100 people through. A plain panel inside the pane,
// never a modal, and once early access is full the same place says so instead of sending the person to Google's error.
// reactive-coverage: static the lines do not change while the pane is open; whether early access is full is read when it opens

import { Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";

export function GmailEarlyNotice(props: { open: boolean }): JSX.Element {
    return (
        <div class="accounts-gmail-early" data-testid="gmail-early-notice">
            <p>
                <strong>{t("connectors.gmailEarly.title")}</strong>
            </p>
            <Show when={props.open} fallback={<p role="status">{t("connectors.gmailEarly.full")}</p>}>
                <p>{t("connectors.gmailEarly.warning")}</p>
                <p>{t("connectors.gmailEarly.why")}</p>
                <p>{t("connectors.gmailEarly.data")}</p>
            </Show>
        </div>
    );
}
