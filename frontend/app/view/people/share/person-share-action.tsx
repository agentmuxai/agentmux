// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Share something" on a person's page: a button that opens a panel of what can be shared with this person from here, today
// your Kanban boards, each with a switch. It is the other face of the same grant a pane's share control makes (one table),
// so a switch here and the faces in a board's header always agree. Audit, files and the Atlas add their own lists as they
// become shareable.

import { createSignal, For, onCleanup, Show, type JSX } from "solid-js";
import { AnchoredPopover } from "@/app/element/anchored-popover";
import { Button, Switch } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { getShareApi } from "./share-api";
import "./share.scss";

interface BoardOption {
    id: string;
    name: string;
}

/** The boards that can be shared: every live one. */
async function liveBoards(): Promise<BoardOption[]> {
    const raw = await RpcApi.KanbanListCommand(TabRpcClient, { board: "all", boards_only: true });
    return (raw.boards ?? []).filter((b) => !b.archived).map((b) => ({ id: b.id, name: b.name }));
}

function BoardsPanel(props: { personId: string }): JSX.Element {
    const [boards, setBoards] = createSignal<BoardOption[] | null>(null);
    const [shared, setShared] = createSignal<ReadonlySet<string>>(new Set());
    const [error, setError] = createSignal(false);
    const api = getShareApi();

    async function load(): Promise<void> {
        try {
            const [list, refs] = await Promise.all([liveBoards(), api.refsSharedWith(props.personId, "kanban_board")]);
            setBoards(list);
            setShared(new Set(refs));
            setError(false);
        } catch {
            setError(true);
        }
    }

    async function toggle(b: BoardOption): Promise<void> {
        const target = { kind: "kanban_board" as const, ref: b.id };
        try {
            if (shared().has(b.id)) await api.revoke(props.personId, target);
            else await api.grant(props.personId, target);
            await load();
        } catch {
            // Read again first: a read that works clears the failure line, and this one has to stay.
            await load();
            setError(true);
        }
    }

    void load();
    const stop = api.subscribe(() => void load());
    onCleanup(stop);

    return (
        <div class="share-panel" data-testid="person-share-panel">
            <div class="share-panel__title">{t("people.share.boards")}</div>
            <div class="share-panel__note">{t("people.share.readOnly")}</div>
            <Show when={error()}>
                <div class="share-panel__error" role="alert">
                    {t("people.share.error")}
                </div>
            </Show>
            <Show when={boards()}>
                {(list) => (
                    <Show when={list().length > 0} fallback={<div class="share-panel__note">{t("people.share.noBoards")}</div>}>
                        <ul class="share-panel__list">
                            <For each={list()}>
                                {(b) => (
                                    <li class="share-panel__row">
                                        <span class="share-panel__name">{b.name}</span>
                                        <Switch
                                            density="compact"
                                            checked={shared().has(b.id)}
                                            onChange={() => void toggle(b)}
                                            ariaLabel={t("people.share.board", { name: b.name })}
                                        />
                                    </li>
                                )}
                            </For>
                        </ul>
                    </Show>
                )}
            </Show>
        </div>
    );
}

export function PersonShareAction(props: { personId: string }): JSX.Element {
    const [open, setOpen] = createSignal(false);
    let anchor: HTMLSpanElement | undefined;
    return (
        <span ref={anchor} class="share-faces">
            <Button density="compact" icon="plus" aria-expanded={open()} data-testid="person-share-open" onClick={() => setOpen(!open())}>
                {t("people.share.something")}
            </Button>
            <Show when={open()}>
                <AnchoredPopover
                    anchor={anchor}
                    placement="bottom-end"
                    operatorOnly
                    onDismiss={() => setOpen(false)}
                    class="share-popover"
                    role="dialog"
                    aria-label={t("people.share.something")}
                >
                    <BoardsPanel personId={props.personId} />
                </AnchoredPopover>
            </Show>
        </span>
    );
}
