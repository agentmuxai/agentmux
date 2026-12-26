// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Agents' requests to install a widget, as a card in the asking agent's pane, or a prompt for the user
 * when the request names no pane (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §10;
 * docs/specs/SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md row 5).
 *
 * srv holds each request (`widgetrequests` event, `widgets.requests` RPC)
 * while the agent's `WidgetInstall` waits. The prompt shows what Settings →
 * Widgets would, and the answer goes to srv the one way an approval can,
 * through the host (`approvals.decideWidget`); the agent hears it from srv.
 */

import { createEffect, createRoot, createSignal, on, type JSX } from "solid-js";

import { ConfirmModal } from "@/app/element/confirm-modal";
import { modalsModel, type ModalCloseProps } from "@/app/store/modalmodel";
import { paneRequests, type PaneRequestHandle } from "@/app/store/pane-requests";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { followSrvList } from "@/app/store/srv-list-feed";
import type { WidgetInstallRequest } from "@/app/store/rpc-api/widgets";
import { TabRpcClient } from "@/app/store/rpc-util";
import { getApi } from "@/util/app-api";
import { WidgetApprovalDetails } from "@/app/view/settings/sections/widget-approval-details";
import { approveLabel, denyLabel, InstallNote, installTitle, WidgetInstallCard } from "./widget-install-card";
import { t } from "@/app/i18n/i18n";

const [requests, setRequests] = createSignal<WidgetInstallRequest[]>([]);

/** Asks srv for its list again; set once the window follows it. */
let askAgain: () => Promise<void> = async () => {};

// The signer is part of a version: a re-signed package is a new prompt.
const keyOf = (r: Pick<WidgetInstallRequest, "id" | "hash" | "signature">) => `${r.id}@${r.hash}@${r.signature?.fingerprint ?? ""}`;

/** Sends the answer to srv through the host, the one way an approval can. */
async function decide(r: WidgetInstallRequest, approve: boolean): Promise<void> {
    try {
        await getApi().approvals.decideWidget(r.id, r.hash, approve, r.signature?.fingerprint ?? "", { kind: r.kind, permissions: r.permissions });
    } catch (e) {
        // An answer that failed may be to a request srv no longer has: its list, asked again, closes what is left of it.
        void askAgain();
        throw e;
    }
}

function InstallRequestPrompt(props: { request: WidgetInstallRequest } & ModalCloseProps): JSX.Element {
    const r = props.request;
    const [error, setError] = createSignal<string | null>(null);
    // Answered elsewhere (Settings, another window): this prompt goes.
    createEffect(() => {
        if (!requests().some((x) => keyOf(x) === keyOf(r))) props.close();
    });
    const answer = async (approve: boolean) => {
        try {
            await decide(r, approve);
            props.close();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    return (
        <ConfirmModal
            open={true}
            title={installTitle(r)}
            attention
            operatorOnly
            // Not signed by the publisher's usual key: the risky choice isn't
            // the bright one, and focus starts on "Don't install".
            destructive={r.signature?.state === "key_changed"}
            confirmLabel={approveLabel(r)}
            cancelLabel={denyLabel(r)}
            onConfirm={() => answer(true)}
            onCancel={() => void answer(false)}
        >
            <InstallNote request={r} />
            <WidgetApprovalDetails pkg={r} />
            {error() && (
                <div class="settings-config-error" role="alert">
                    {error()}
                </div>
            )}
        </ConfirmModal>
    );
}

// The card sits in every window's registry and shows in the one that has the pane; srv's attention event for
// the pane gives the tone and the notification.
function showCard(r: WidgetInstallRequest): PaneRequestHandle {
    return paneRequests.push(r.block_id, {
        source: "widget-install",
        operatorOnly: true,
        Component: WidgetInstallCard,
        props: { request: r, decide: (approve: boolean) => decide(r, approve) },
        summary: r.source
            ? installTitle(r)
            : t(r.installed_version ? "widgetInstall.summaryUpdate" : "widgetInstall.summaryInstall", { agent: r.agent, name: r.name }),
        waits: false,
        // The pane was closed with the question open: No.
        onGone: () => void decide(r, false).catch(() => {}),
    });
}

function showPrompt(r: WidgetInstallRequest): null {
    modalsModel.openModal(InstallRequestPrompt, { request: r });
    return null;
}

let started = false;

/** Follow srv's requests and open a prompt for each new one. Call once. */
export function startWidgetInstallRequests(): void {
    if (started || typeof getApi()?.approvals?.decideWidget !== "function") return;
    started = true;
    // What asks for each request, and the pane it named when it did: a request that later names none (agents in two
    // panes now wait on it) is asked in the window instead.
    const shown = new Map<string, { blockId: string; card: PaneRequestHandle | null }>();
    createRoot(() =>
        createEffect(
            on(requests, (list) => {
                const live = new Set(list.map(keyOf));
                for (const [k, asked] of [...shown]) {
                    if (live.has(k)) continue;
                    asked.card?.close();
                    shown.delete(k);
                }
                for (const r of list) {
                    const asked = shown.get(keyOf(r));
                    if (asked?.blockId === r.block_id) continue;
                    asked?.card?.close();
                    shown.set(keyOf(r), { blockId: r.block_id, card: r.block_id ? showCard(r) : showPrompt(r) });
                }
            })
        )
    );
    askAgain = followSrvList({
        name: "widget install requests",
        subscribe: (onAnswer) => onMuxEvent(WpsEvent.WidgetRequests, onAnswer),
        fetch: () => RpcApi.WidgetsRequestsCommand(TabRpcClient),
        take: (answer) => setRequests(answer.requests),
    });
}
