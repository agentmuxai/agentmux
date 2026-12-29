// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Agents' requests to upgrade AgentMux, as a prompt in every window
 * (docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md §5.1).
 *
 * srv holds each request (`app:upgraderequests` event, `app.upgrade-requests`
 * RPC) that an agent made without the user's own turn asking for it. The
 * answer goes to srv the one way an approval can, through the host
 * (`approvals.decideUpgrade`). Upgrade now starts the download and the
 * restart (the launcher asks nothing more); Later
 * declines. Either way srv tells the agent.
 */

import { createEffect, createRoot, createSignal, on, type JSX } from "solid-js";

import { ConfirmModal } from "@/app/element/confirm-modal";
import { modalsModel, type ModalCloseProps } from "@/app/store/modalmodel";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { getApi } from "@/util/app-api";
import { RpcApi } from "@/app/store/rpc-api";
import { followSrvList } from "@/app/store/srv-list-feed";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { UpgradeRequest } from "@/types/rpc/UpgradeRequest";
import { t } from "@/app/i18n/i18n";

const [requests, setRequests] = createSignal<UpgradeRequest[]>([]);

/** Asks srv for its list again; set once the window follows it. */
let askAgain: () => Promise<void> = async () => {};

/** The requests waiting for the user, as srv last said. */
export { requests as upgradeRequests };

function UpgradeRequestPrompt(props: { request: UpgradeRequest } & ModalCloseProps): JSX.Element {
    const r = props.request;
    const [error, setError] = createSignal<string | null>(null);
    // Answered elsewhere (another window): this prompt goes.
    createEffect(() => {
        if (!requests().some((x) => x.id === r.id)) props.close();
    });
    const decide = async (accept: boolean) => {
        try {
            await getApi().approvals.decideUpgrade!(r.id, r.version, accept);
            setRequests((list) => list.filter((x) => x.id !== r.id));
            props.close();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
            // An answer that failed may be to a request srv no longer has: its list, asked again, closes what is left of it.
            void askAgain();
        }
    };
    return (
        <ConfirmModal
            open={true}
            title={t("upgradeRequest.title", { agent: r.agent, version: r.version })}
            attention
            promptClass="confirm"
            operatorOnly
            confirmLabel={t("upgradeRequest.confirm")}
            cancelLabel={t("upgradeRequest.later")}
            onConfirm={() => decide(true)}
            onCancel={() => void decide(false)}
        >
            <p class="upgrade-request-reason">{r.reason}</p>
            <p class="upgrade-request-note">
                {t("upgradeRequest.note")}
            </p>
            {error() && (
                <div class="settings-config-error" role="alert">
                    {error()}
                </div>
            )}
        </ConfirmModal>
    );
}

let started = false;

/** Follow srv's upgrade requests and open a prompt for each new one. Call once. */
export function startUpgradeRequests(): void {
    // Only a host that can relay the answer can show the prompt.
    if (started || typeof getApi()?.approvals?.decideUpgrade !== "function") return;
    started = true;
    const shown = new Set<string>();
    createRoot(() =>
        createEffect(
            on(requests, (list) => {
                const live = new Set(list.map((r) => r.id));
                for (const id of [...shown]) if (!live.has(id)) shown.delete(id);
                for (const r of list) {
                    if (shown.has(r.id)) continue;
                    shown.add(r.id);
                    modalsModel.openModal(UpgradeRequestPrompt, { request: r });
                }
            })
        )
    );
    askAgain = followSrvList({
        name: "upgrade requests",
        subscribe: (onAnswer) => onMuxEvent(WpsEvent.AppUpgradeRequests, onAnswer),
        fetch: () => RpcApi.AppUpgradeRequestsCommand(TabRpcClient),
        take: (answer) => setRequests(answer.requests),
    });
}
