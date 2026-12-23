// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Sharing a board with the person's other computers on their network (SPEC_SHARED_KANBAN_ACROSS_MACHINES), inside
// the board's row in "Manage boards…". Off until they switch it on, and switching it on first says how many cards
// go to which computers. A computer not yet proven to be theirs waits here for their yes.

import { createSignal, For, Show, type JSX } from "solid-js";

import { Button, Pill } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";

import type { KanbanSectionState } from "./kanban-section-state";
import type { KanbanBoardInfo, KanbanSharePreview, KanbanShareStatus } from "./kanban-types";

/** What is shared and who waits, read when the panel opens and after every move. */
export function createShareStatus(s: KanbanSectionState) {
    const [status, setStatus] = createSignal<KanbanShareStatus>({ boards: [], waiting: [] });
    const refresh = async () => {
        const res = (await s.model.act({ action: "share_status" })) as unknown as KanbanShareStatus | null;
        if (res?.boards) setStatus(res);
    };
    void refresh();
    return { status, refresh };
}

export type ShareStatus = ReturnType<typeof createShareStatus>;

function names(computers: readonly string[]): string {
    return computers.length ? computers.join(", ") : t("kanbanBoard.share.none");
}

export function BoardShare(props: { s: KanbanSectionState; b: KanbanBoardInfo; share: ShareStatus }): JSX.Element {
    const { s, b, share } = props;
    const [asking, setAsking] = createSignal<KanbanSharePreview | null>(null);
    const [busy, setBusy] = createSignal(false);
    const row = () => share.status().boards.find((x) => x.board === b.id);
    const shared = () => (row()?.on ? row() : undefined);
    // Who switched it last, so a switch an agent made is seen on the board it was made on.
    const switched = () => {
        const r = row();
        if (!r || r.by === null) return undefined;
        const by = r.by || t("kanbanBoard.share.you");
        return t(r.on ? "kanbanBoard.share.onBy" : "kanbanBoard.share.offBy", { by });
    };
    const waiting = () => share.status().waiting.filter((w) => w.board === b.id);
    const move = async (action: "share_on" | "share_off" | "share_allow", more: { machine?: string } = {}) => {
        if (busy()) return;
        setBusy(true);
        await s.model.act({ action, board: b.slug, ...more });
        await share.refresh();
        setBusy(false);
        setAsking(null);
    };
    const ask = async () => {
        const res = (await s.model.act({ action: "share_preview", board: b.slug })) as unknown as KanbanSharePreview | null;
        if (res) setAsking(res);
    };
    return (
        <div class="kanban-boards__sharing" data-testid={`kanban-boards-share-${b.slug}`}>
            <Show
                when={shared()}
                fallback={
                    <Show when={!asking()}>
                        <Button density="compact" tone="quiet" icon="network-wired" onClick={() => void ask()}>
                            {t("kanbanBoard.share.share")}
                        </Button>
                    </Show>
                }
            >
                {(on) => (
                    <>
                        <Pill icon="network-wired" tone="accent">
                            {t("kanbanBoard.share.shared", { n: String(on().computers) })}
                        </Pill>
                        <Button density="compact" tone="quiet" busy={busy()} onClick={() => void move("share_off")}>
                            {t("kanbanBoard.share.stop")}
                        </Button>
                    </>
                )}
            </Show>
            <Show when={switched()}>{(line) => <span class="kanban-boards__by">{line()}</span>}</Show>
            <Show when={asking()}>
                {(p) => (
                    <div class="kanban-boards__confirm" role="group" aria-label={t("kanbanBoard.share.share")}>
                        <span>{t("kanbanBoard.share.confirm", { n: String(p().cards), computers: names(p().computers) })}</span>
                        <Button density="compact" tone="accent" busy={busy()} onClick={() => void move("share_on")}>
                            {t("kanbanBoard.share.yes")}
                        </Button>
                        <Button density="compact" tone="quiet" onClick={() => setAsking(null)}>
                            {t("kanbanBoard.share.cancel")}
                        </Button>
                    </div>
                )}
            </Show>
            <For each={waiting()}>
                {(w) => (
                    <div class="kanban-boards__confirm" role="group">
                        <span>{t("kanbanBoard.share.waiting", { computer: w.label })}</span>
                        <Button density="compact" tone="accent" busy={busy()} onClick={() => void move("share_allow", { machine: w.machine })}>
                            {t("kanbanBoard.share.allow")}
                        </Button>
                    </div>
                )}
            </For>
        </div>
    );
}
