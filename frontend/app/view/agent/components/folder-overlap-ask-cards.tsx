// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's ask for the go-ahead with a host agent that shares a folder with a container agent, as a card in the
 * asking agent's pane, above its composer (`backend/folder_overlap_asks.rs`; the same card dock as an agent's Vault
 * request). srv keeps each ask (`folderoverlapasks` event, `folderoverlapasks` RPC) and the person answers with one
 * click: Go ahead is `folderoverlapaccept` and Don't open is `folderoverlapdecline`, which only this window can make.
 * The card is drawn from srv's own record of the ask, never from words the agent wrote, and goes when srv's list no
 * longer has the pair.
 */

import { Show, type JSX } from "solid-js";
import { promptClassOf } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { paneRequests, type PaneRequestHandle, type PaneRequestProps } from "@/app/store/pane-requests";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { declineSharedFolder, goAheadWithSharedFolder } from "@/app/view/agent/shared-folder-ask";
import type { FolderAsk } from "@/types/rpc/FolderAsk";
import { createAskFeed, createCardAnswer } from "./ask-feed";
import "./vault-request-card/vault-request-card.scss";

interface FolderOverlapAskCardProps extends PaneRequestProps {
    ask: FolderAsk;
    goAhead: () => Promise<void>;
    decline: () => Promise<void>;
}

/** The ask: who asks, which two agents share a folder, what that means, and the two answers. */
function FolderOverlapAskCard(props: FolderOverlapAskCardProps): JSX.Element {
    const { busy, error, answer } = createCardAnswer(() => props.close());
    const title = () =>
        props.ask.agent
            ? t("agentPicker.sharedFolder.askTitle", { agent: props.ask.agent, host: props.ask.host_name })
            : t("agentPicker.sharedFolder.resumeTitle", { host: props.ask.host_name });
    return (
        <section class="vault-request-card" data-prompt-class={promptClassOf("pane.folder-overlap")} aria-label={title()} data-testid="folder-overlap-ask-card">
            <PromptHeader class={promptClassOf("pane.folder-overlap")} />
            <h3 class="vault-request-card-title">{title()}</h3>
            <div class="vault-request-card-body">
                <p data-testid="folder-overlap-ask-text">
                    {t("agentPicker.sharedFolder.body", { containers: props.ask.container_name, host: props.ask.host_name })}
                </p>
                <p class="warden-manager-dim">{t("agentPicker.sharedFolder.hint")}</p>
                <Show when={error()}>
                    <p role="alert">{error()}</p>
                </Show>
            </div>
            <div class="vault-request-card-actions">
                <Button tone="quiet" disabled={busy()} onClick={() => answer(props.decline)} data-testid="folder-overlap-ask-decline">
                    {t("agentPicker.sharedFolder.cancel")}
                </Button>
                <Button tone="accent" busy={busy()} onClick={() => answer(props.goAhead)} data-testid="folder-overlap-ask-go-ahead">
                    {t("agentPicker.sharedFolder.goAhead")}
                </Button>
            </div>
        </section>
    );
}

function showCard(ask: FolderAsk): PaneRequestHandle {
    return paneRequests.push(ask.block_id, {
        source: "folder-overlap-ask",
        operatorOnly: true,
        Component: FolderOverlapAskCard,
        props: { ask, goAhead: () => feed.answer(() => goAheadWithSharedFolder([ask])), decline: () => feed.answer(() => declineSharedFolder(ask)) },
        what: ask.agent ? "asks you to open an agent" : "waits for your go-ahead to resume",
        summary: ask.agent ? `${ask.agent}: open ${ask.host_name}` : `${ask.host_name}: waits for your go-ahead`,
    });
}

/**
 * One card per ask of srv's list, in the asking agent's pane, for as long as the list has it. An ask is its pair of
 * agents; a pair the newest asker moved to another pane has its card there.
 */
const feed = createAskFeed<FolderAsk, { asks: FolderAsk[] }>({
    name: "folder overlap asks",
    subscribe: (onAnswer) => onMuxEvent(WpsEvent.FolderOverlapAsks, onAnswer),
    fetch: () => RpcApi.FolderOverlapAsksCommand(TabRpcClient),
    listOf: (answer) => answer.asks,
    keyOf: (ask) => `${ask.host_id}:${ask.container_id}`,
    placeOf: (ask) => ask.block_id,
    show: showCard,
});

/** Shows every agent's ask for the go-ahead as a card in its pane. Call once per window. */
export function startFolderOverlapAsks(): void {
    feed.start();
}
