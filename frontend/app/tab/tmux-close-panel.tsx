// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What closing a tab mirrored from tmux asks: the window lives in tmux, so the answer is not only "close". The
 * panel hangs under the tab (an anchored popover, as the tab's colour menu does) with the three outcomes: Cancel,
 * Hide the tab (the window keeps running in tmux) and Kill the window (it ends in tmux, and the tab with it).
 */

import { t } from "@/app/i18n/i18n";
import { AnchoredPopover } from "@/app/element/anchored-popover";
import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { fireAndForget } from "@/util/util";
import { Show, type JSX } from "solid-js";
import { getObjectValue, makeORef } from "../store/mos";

/** The tmux window a tab mirrors, with what is needed to address it; null for an ordinary tab. */
export function tmuxWindowOf(tabId: string): { connection: string; session: string; window: string; name: string } | null {
    const tab = getObjectValue<Tab>(makeORef("tab", tabId));
    const meta = tab?.meta as Record<string, unknown> | undefined;
    const session = meta?.["tmux:session"];
    const window = meta?.["tmux:window"];
    if (typeof session !== "string" || !session || typeof window !== "string" || !window) return null;
    const connection = meta?.["tmux:conn"];
    return {
        connection: typeof connection === "string" && connection ? connection : "local",
        session,
        window,
        name: tab?.name ?? session,
    };
}

/**
 * Sends the person's choice to the mirror, which hides the tab or kills the window. False when no mirror holds the
 * tab (the session was detached, or srv restarted): nothing was done, and the tab is only a tab.
 */
export async function chooseForTmuxWindow(tabId: string, action: "hide" | "kill"): Promise<boolean> {
    const target = tmuxWindowOf(tabId);
    if (!target) return false;
    const result = await RpcApi.TmuxWindowCommand(TabRpcClient, {
        connection: target.connection,
        session: target.session,
        window: target.window,
        action,
    });
    return result.sent;
}

export function TmuxClosePanel(props: {
    tabId: string | null;
    onDone: () => void;
    /** The choice reached no mirror: close the tab as any tab is closed. */
    onUnmirrored: (tabId: string) => void;
}): JSX.Element {
    const target = () => (props.tabId ? tmuxWindowOf(props.tabId) : null);
    const anchor = () => (props.tabId ? document.querySelector(`[data-tab-id="${props.tabId}"]`) : null);
    const choose = (action: "hide" | "kill") => async () => {
        const id = props.tabId;
        props.onDone();
        if (!id) return;
        fireAndForget(async () => {
            if (!(await chooseForTmuxWindow(id, action))) props.onUnmirrored(id);
        });
    };
    return (
        <Show when={target()}>
            {(window) => (
                <AnchoredPopover
                    anchor={anchor()}
                    placement="bottom-start"
                    gutter={4}
                    fitHeight
                    hideUntilPlaced
                    overlayKeys
                    operatorOnly
                    shellClass="anchored-popover--menu"
                    class="tmux-close-panel"
                    onDismiss={() => props.onDone()}
                >
                    <ConfirmPanel
                        title={t("tmux.close.title", { name: window().name })}
                        confirmLabel={t("tmux.close.kill")}
                        cancelLabel={t("tmux.close.cancel")}
                        destructive
                        alternate={{ label: t("tmux.close.hide"), onClick: choose("hide") }}
                        onConfirm={choose("kill")}
                        onCancel={() => props.onDone()}
                    >
                        {t("tmux.close.body", { session: window().session })}
                    </ConfirmPanel>
                </AnchoredPopover>
            )}
        </Show>
    );
}
