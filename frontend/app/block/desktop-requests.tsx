// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent asking to drive a native app, as a card in its own pane, or a prompt in every window when the
 * request names no pane (docs/specs/SPEC_DESKTOP_DRIVING_2026_10_20.md §5.4;
 * docs/specs/SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md row 4).
 *
 * srv holds each request (`app:desktop` event, `app.desktop` RPC) while the
 * agent's `Desktop` call waits. The answer goes to srv the one way an approval
 * can, through the host (`approvals.decideDesktop`), so no agent can approve
 * its own request. Closing the prompt without choosing is a No.
 */

import { createEffect, createRoot, createSignal, on, type JSX } from "solid-js";

import { Modal } from "@/app/element/modal";
import { ModalBody, ModalFooter, ModalHeader } from "@/app/element/modal-parts";
import { Button } from "@/app/element/ui";
import { promptClassOf, promptTone } from "@/app/element/ui/prompt-class";
import { modalsModel, type ModalCloseProps } from "@/app/store/modalmodel";
import { paneRequests, type PaneRequestHandle } from "@/app/store/pane-requests";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { getApi } from "@/util/app-api";
import { RpcApi } from "@/app/store/rpc-api";
import { followSrvList } from "@/app/store/srv-list-feed";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { DesktopGrantView } from "@/types/rpc/DesktopGrantView";
import type { TakeoverView } from "@/types/rpc/TakeoverView";
import type { DesktopRequest } from "@/types/rpc/DesktopRequest";
import { DesktopRequestCard, type DesktopChoice } from "./desktop-request-card";
import { DesktopTakeoverCard } from "./desktop-takeover-card";
import { t } from "@/app/i18n/i18n";

const [requests, setRequests] = createSignal<DesktopRequest[]>([]);
const [grants, setGrants] = createSignal<DesktopGrantView[]>([]);
const [takeover, setTakeover] = createSignal<TakeoverView | null>(null);
/** The full control in force, if any. */
export { takeover as desktopTakeover };

/** Asks srv for its list again; set once the window follows it. */
let askAgain: () => Promise<void> = async () => {};

/** The requests waiting for the user, as srv last said. */
export { requests as desktopRequests };
/** The apps agents may drive right now, as srv last said. */
export { grants as desktopGrants };

/** Sends the answer to srv through the host, the one way an approval can, and drops the request from the list. */
async function decideRequest(r: DesktopRequest, choice: DesktopChoice): Promise<void> {
    try {
        await getApi().approvals.decideDesktop!(r.id, choice);
    } catch (e) {
        // An answer that failed may be to a request srv no longer has: its list, asked again, closes what is left of it.
        void askAgain();
        throw e;
    }
    setRequests((list) => list.filter((x) => x.id !== r.id));
}

// The card sits in every window's registry and shows in the one that has the pane; srv's attention event for
// the pane gives the tone and the notification.
function showCard(r: DesktopRequest): PaneRequestHandle {
    return paneRequests.push(r.block_id, {
        source: "desktop",
        operatorOnly: true,
        Component: r.takeover ? DesktopTakeoverCard : DesktopRequestCard,
        props: { request: r, decide: (choice: DesktopChoice) => decideRequest(r, choice) },
        summary: r.takeover ? `${r.agent}: full control` : `${r.agent}: control ${r.app}`,
        waits: false,
        // The pane was closed with the question open: No.
        onGone: () => void decideRequest(r, "deny").catch(() => {}),
    });
}

function DesktopRequestPrompt(props: { request: DesktopRequest } & ModalCloseProps): JSX.Element {
    const r = props.request;
    const [error, setError] = createSignal<string | null>(null);
    // Answered elsewhere (another window): this prompt goes.
    createEffect(() => {
        if (!requests().some((x) => x.id === r.id)) props.close();
    });
    const decide = async (choice: DesktopChoice) => {
        try {
            await decideRequest(r, choice);
            props.close();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    return (
        <Modal open={true} operatorOnly onClose={() => void decide("deny")} size="sm">
            <ModalHeader title={t("desktopRequest.title", { agent: r.agent, app: r.app })} promptClass={promptClassOf("desktop.request")} />
            <ModalBody>
                <p class="desktop-request-window">{r.title ? t("desktopRequest.window", { title: r.title }) : null}</p>
                <p class="desktop-request-note">
                    {t("desktopRequest.note")}
                </p>
                {error() && (
                    <div class="settings-config-error" role="alert">
                        {error()}
                    </div>
                )}
            </ModalBody>
            <ModalFooter>
                <Button data-modal-dismiss onClick={() => decide("deny")}>
                    {t("desktopRequest.deny")}
                </Button>
                <Button onClick={() => decide("session")}>{t("desktopRequest.session")}</Button>
                <Button tone={promptTone(promptClassOf("desktop.request"))} onClick={() => decide("timed")}>
                    {t("desktopRequest.timed", { minutes: r.grant_minutes })}
                </Button>
            </ModalFooter>
        </Modal>
    );
}

let started = false;

/** Follow srv's desktop requests and ask for each new one. Call once. */
export function startDesktopRequests(): void {
    // Only a host that can relay the answer can show the prompt.
    if (started || typeof getApi()?.approvals?.decideDesktop !== "function") return;
    started = true;
    // What asks for each request: its pane's card, or null for the window prompt.
    const shown = new Map<string, PaneRequestHandle | null>();
    createRoot(() =>
        createEffect(
            on(requests, (list) => {
                const live = new Set(list.map((r) => r.id));
                for (const [id, card] of [...shown]) {
                    if (live.has(id)) continue;
                    card?.close();
                    shown.delete(id);
                }
                for (const r of list) {
                    if (shown.has(r.id)) continue;
                    if (r.block_id) shown.set(r.id, showCard(r));
                    else {
                        shown.set(r.id, null);
                        modalsModel.openModal(DesktopRequestPrompt, { request: r });
                    }
                }
            })
        )
    );
    askAgain = followSrvList({
        name: "desktop requests",
        subscribe: (onAnswer) => onMuxEvent(WpsEvent.AppDesktop, onAnswer),
        fetch: () => RpcApi.AppDesktopCommand(TabRpcClient),
        take: (answer) => {
            setRequests(answer.requests);
            setGrants(answer.grants);
            setTakeover(answer.takeover ?? null);
        },
    });
}
