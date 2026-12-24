// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createSignal, Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { loadGooglePanel, SERVICES, type GooglePanel } from "@/app/view/accounts/google-services";

/** "Ada (Drive, Gmail)" for each agent given a service: access given this way has no sign-in link to find it by. */
const holders = (panel: GooglePanel): string[] =>
    panel.agents.flatMap((agent) => {
        const held = SERVICES.filter((s) => agent.levels[s.service]).map((s) => s.label);
        return held.length > 0 ? [`${agent.name} (${held.join(", ")})`] : [];
    });

/** What deleting a Google account takes with it: the agents' Gmail, Calendar or Drive, and the record of their use.
 *  Said in general until srv has answered, and where it can't be asked (outside the desktop app). */
export function GoogleDeleteLosses(props: { accountId: string }): JSX.Element {
    const [panel, setPanel] = createSignal<GooglePanel | null>(null);
    loadGooglePanel(props.accountId).then(setPanel, () => {});
    const lose = () => {
        const read = panel();
        return read ? holders(read) : [];
    };
    return (
        <>
            <Show when={!panel()}>
                <p>{t("accountsTab.delete.googleAny")}</p>
            </Show>
            <Show when={lose().length > 0}>
                <p>{t("accountsTab.delete.googleLosers", { agents: lose().join(", ") })}</p>
            </Show>
            <Show when={!panel() || panel()!.calls.length > 0}>
                <p>{t("accountsTab.delete.googleRecord")}</p>
            </Show>
        </>
    );
}
