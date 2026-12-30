// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getApi } from "@/util/app-api";
import type { ModalLayerApi } from "@/element/modal-layer";
import type { BrowserViewModel } from "./browser-model";

export type AuthChallenge = {
    request_id: string;
    origin: string;
    host: string;
    port: number;
    realm: string;
    is_proxy: boolean;
};

/** Gives the host what the person typed, and saves it if they asked for that. */
function sendAnswer(
    { model, diag }: { model: BrowserViewModel; diag: (msg: string) => void },
    c: AuthChallenge,
    username: string,
    password: string,
    save: boolean
): void {
    diag(`auth-submit request_id=${c.request_id} save=${save}`);
    void getApi().browserPanes.authSubmit(c.request_id, username, password).catch((e) => diag(`auth-submit-failed err=${String(e)}`));
    // Opt-in save — a wholly separate IPC call (not a flag on
    // browser_pane_auth_submit) so that command's contract
    // stays byte-for-byte unchanged. A save failure never
    // affects the page load: auth already succeeded via the
    // call above regardless of what happens here.
    if (!save) return;
    void getApi()
        .browserPanes.authSave({
            blockId: model.blockId,
            origin: c.origin,
            realm: c.realm,
            isProxy: c.is_proxy,
            username,
            password,
        })
        .catch((e) => diag(`auth-save-failed err=${String(e)}`));
}

/**
 * The sign-in prompts of one browser pane, one box at a time. Two protected subresources on the same page (or two
 * panes in the same tab) can challenge before the person resolves the first prompt; an unconditional
 * modalLayer.open would replace the visible box, and the unmounted panel's cleanup would cancel the earlier
 * challenge. So new arrivals queue, and the next opens after the active one is resolved.
 */
export function createSignInQueue(params: {
    model: BrowserViewModel;
    modalLayer: ModalLayerApi;
    diag: (msg: string) => void;
}) {
    const { model, modalLayer, diag } = params;
    // In-flight request ids: the ones shown or queued and neither answered nor over.
    const pending = new Set<string>();
    const queue: AuthChallenge[] = [];
    let active = false;
    let activeId = "";

    const open = (c: AuthChallenge) => {
        active = true;
        activeId = c.request_id;
        modalLayer.open({
            kind: "browser-auth",
            blockId: model.blockId,
            requestId: c.request_id,
            origin: c.origin || `${c.host}:${c.port}`,
            realm: c.realm,
            isProxy: c.is_proxy,
            onSubmit: (username, password, save) => {
                pending.delete(c.request_id);
                sendAnswer(params, c, username, password, save);
                active = false;
                drain();
            },
            onCancel: () => {
                // Not pending: the host settled it, and there is nothing to cancel.
                if (pending.delete(c.request_id)) {
                    diag(`auth-cancel request_id=${c.request_id}`);
                    void getApi().browserPanes.authCancel(c.request_id).catch(() => {});
                }
                active = false;
                drain();
            },
        });
    };
    const drain = () => {
        if (active || queue.length === 0) return;
        const next = queue.shift()!;
        // Held while the next one waits its turn, so that nothing opens beside it.
        active = true;
        // Defer to a microtask so the prior modal's onCleanup has run
        // before we mount the next one — replacing synchronously would
        // re-trigger the cleanup-cancel path the queue exists to prevent.
        queueMicrotask(() => {
            active = false;
            if (pending.has(next.request_id)) open(next);
            else drain();
        });
    };

    return {
        /** Whether any prompt is waiting for the person. */
        asking: () => active || queue.length > 0 || pending.size > 0,
        /** A challenge from the host. One it sends again is already here. */
        add: (c: AuthChallenge) => {
            if (pending.has(c.request_id)) return;
            pending.add(c.request_id);
            if (active) {
                diag(`auth-queue request_id=${c.request_id} depth=${queue.length + 1}`);
                queue.push(c);
            } else {
                open(c);
            }
        },
        /** The host is done with these prompts: answered another way, the page moved on, or they timed out. */
        settle: (ids: string[]) => {
            for (const id of ids) pending.delete(id);
            for (let i = queue.length - 1; i >= 0; i--) {
                if (ids.includes(queue[i].request_id)) queue.splice(i, 1);
            }
            // Closing the panel runs its cancel, which finds the prompt no longer pending.
            if (active && ids.includes(activeId)) modalLayer.close();
        },
        /** The pane is going: cancel what is still parked on the host, active and queued. */
        dispose: () => {
            for (const id of pending) {
                getApi().browserPanes.authCancel(id).catch(() => {});
            }
            pending.clear();
            queue.length = 0;
            active = false;
        },
    };
}
