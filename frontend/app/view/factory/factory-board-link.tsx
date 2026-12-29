// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A factory's own Kanban board, linked from the Factory pane. The Kanban shows the default board for one that is gone, so the
// board is looked up first, by its id, and the pane says why when it is not opened.

import { openKanbanBoard } from "@/app/deeplinks/open-view";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import type { KanbanBoardInfo } from "../kanban/kanban-types";

/** Opens the Kanban on `board`. Returns null, or the words for why it was not opened. */
export async function openFactoryBoard(board: KanbanBoardInfo): Promise<string | null> {
    let found: KanbanBoardInfo | undefined;
    try {
        // The changes since now: every board comes with the answer, and no tasks do.
        const list = await RpcApi.KanbanListCommand(TabRpcClient, { board: "all", since: Date.now() });
        found = list.boards?.find((b) => b.id === board.id);
    } catch {
        return t("factory.kanban.failed", { name: board.name });
    }
    if (!found) return t("factory.kanban.deleted", { name: board.name });
    if (found.archived) return t("factory.kanban.archived", { name: found.name });
    await openKanbanBoard(found.slug);
    return null;
}

/** The link, by the board's name. */
export function FactoryBoardLink(props: { board: KanbanBoardInfo; onRefused: (why: string) => void }) {
    const open = () => {
        void openFactoryBoard(props.board).then((why) => {
            if (why) props.onRefused(why);
        });
    };
    return (
        <Button variant="link" class="factory-board-link" onClick={open}>
            {t("factory.kanban.open", { name: props.board.name })}
        </Button>
    );
}
