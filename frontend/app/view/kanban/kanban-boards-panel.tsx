// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Creating and managing boards (SPEC_SHARED_KANBAN_ACROSS_MACHINES_2026_11_01.md §9.2), as a panel in the
// pane, never a modal: the picker's "New board" and "Manage boards…" open it. Every row's moves are the
// ones agents have through `Tasks` (`board_edit`, `board_archive`, …); the operator makes them through
// `kanban.act`. Rename keeps the slug, so refs keep working. Delete is only for an archived board, and a
// board with tasks waits out a visible countdown with a veto.

import { createEffect, createMemo, createSignal, Show, type JSX } from "solid-js";

import { Button, CloseButton, MenuTrigger, Pill, TextInput, type MenuEntry } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { useTick } from "@/app/hook/useTick";
import { t } from "@/app/i18n/i18n";
import { Key } from "@/util/keyed";

import { secondsLeft, tierOf } from "./kanban-boards";
import type { KanbanSectionState } from "./kanban-section-state";
import type { KanbanBoardInfo } from "./kanban-types";

/** The agents a board can be limited to: those running now, and any the board already names. */
export function agentChoices(running: readonly string[], named: readonly string[]): string[] {
    return [...new Set([...running, ...named])].sort((a, b) => a.localeCompare(b));
}

/** The menu that limits a board to some agents: "All agents", or a tick on each that sees it. */
export function agentEntries(choices: readonly string[], seen: readonly string[], onChange: (agents: string[]) => void): MenuEntry[] {
    const toggle = (name: string) => onChange(seen.includes(name) ? seen.filter((n) => n !== name) : [...seen, name]);
    return [
        { label: t("kanbanBoard.boards.allAgents"), type: "radio", checked: seen.length === 0, onSelect: () => onChange([]) },
        { label: "", divider: true },
        ...choices.map((name) => ({ label: name, type: "checkbox" as const, checked: seen.includes(name), onSelect: () => toggle(name) })),
    ];
}

function agentsWords(seen: readonly string[]): string {
    if (seen.length === 0) return t("kanbanBoard.boards.allAgents");
    return seen.length <= 2 ? seen.join(", ") : t("kanbanBoard.boards.nAgents", { n: seen.length });
}

function BoardRow(props: { s: KanbanSectionState; b: KanbanBoardInfo; now: number }): JSX.Element {
    const s = props.s;
    // Read the board live: the row stays mounted while its counts change, and the fresh board object arrives as a prop.
    const b = () => props.b;
    const [name, setName] = createSignal(b().name);
    // A rename from elsewhere (an agent's board_edit) shows here too. Only a new server name replaces what is
    // typed: a count change sends a fresh board object whose name is the same, and must not reset the input.
    let lastName = b().name;
    createEffect(() => {
        const server = props.b.name;
        if (server === lastName) return;
        lastName = server;
        setName(server);
    });
    const act = (action: Parameters<typeof s.model.act>[0]["action"], more: object = {}) =>
        s.model.act({ action, board: b().slug, ...more });
    const rename = () => {
        const next = name().trim();
        if (!next) return setName(b().name);
        if (next !== b().name) void act("board_edit", { name: next });
    };
    const left = () => secondsLeft(b().pending_delete_at, props.now);
    const choices = () => agentChoices(s.agents().map((a) => a.name), b().agents);
    return (
        <li class="kanban-boards__row" data-testid={`kanban-boards-row-${b().slug}`}>
            <div class="kanban-boards__main">
                <TextInput
                    density="compact"
                    aria-label={t("kanbanBoard.boards.nameOf", { slug: b().slug })}
                    value={name()}
                    onInput={(e) => setName(e.currentTarget.value)}
                    onBlur={rename}
                    onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
                />
                <code class="kanban-boards__slug" {...tip(t("kanbanBoard.boards.refTip"))}>{b().slug}#</code>
                <Show when={b().default}>
                    <Pill tone="accent">{t("kanbanBoard.picker.default")}</Pill>
                </Show>
                <Show when={b().archived}>
                    <Pill>{t("kanbanBoard.boards.archived")}</Pill>
                </Show>
                <span class="kanban-boards__count" {...tip(tierOf(b().tier).label)}>
                    {t("kanbanBoard.boards.counts", { open: String(b().open), total: String(b().total) })}
                </span>
            </div>
            <div class="kanban-boards__actions">
                <MenuTrigger items={agentEntries(choices(), b().agents, (agents) => void act("board_edit", { agents }))} aria-label={t("kanbanBoard.boards.agentsSee", { name: b().name })}>
                    <Button density="compact" tone="quiet" icon="user-group" {...tip(t("kanbanBoard.boards.whichAgents"))}>
                        {agentsWords(b().agents)}
                    </Button>
                </MenuTrigger>
                <Show when={!b().default && !b().archived}>
                    <Button density="compact" tone="quiet" onClick={() => act("board_default")}>
                        {t("kanbanBoard.boards.makeDefault")}
                    </Button>
                </Show>
                <Show when={!b().default}>
                    <Button density="compact" tone="quiet" onClick={() => act(b().archived ? "board_unarchive" : "board_archive")}>
                        {b().archived ? t("kanbanBoard.boards.unarchive") : t("kanbanBoard.boards.archive")}
                    </Button>
                </Show>
                <Show when={b().archived && !b().default && !b().pending_delete_at}>
                    <Button
                        density="compact"
                        tone="danger"
                        icon="trash"
                        {...tip(
                            b().total > 0 ? t("kanbanBoard.boards.deleteTasksTip", { n: String(b().total) }) : t("kanbanBoard.boards.deleteTip")
                        )}
                        onClick={() => act("board_delete")}
                    >
                        {t("kanbanBoard.boards.delete")}
                    </Button>
                </Show>
                <Show when={b().pending_delete_at}>
                    <Button density="compact" tone="accent" icon="rotate-left" onClick={() => act("board_cancel_delete")}>
                        {t("kanbanBoard.boards.keepIt", { s: left() })}
                    </Button>
                </Show>
            </div>
        </li>
    );
}

function NewBoard(props: { s: KanbanSectionState }): JSX.Element {
    const s = props.s;
    const [name, setName] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    const submit = async (e?: Event) => {
        e?.preventDefault();
        if (!name().trim() || busy()) return;
        setBusy(true);
        const res = await s.model.act({ action: "board_create", name: name().trim() });
        setBusy(false);
        if (!res) return;
        setName("");
        // Show the board that was made.
        const slug = (res as { board?: { slug?: string } }).board?.slug;
        if (slug) s.selectBoard(slug);
    };
    return (
        <form class="kanban-boards__new" onSubmit={(e) => void submit(e)}>
            <TextInput
                density="compact"
                placeholder={t("kanbanBoard.boards.newName")}
                aria-label={t("kanbanBoard.boards.newName")}
                value={name()}
                onInput={(e) => setName(e.currentTarget.value)}
                autofocus={s.managing() === "new"}
            />
            <span class="kanban-boards__share" {...tip(t("kanbanBoard.boards.shareTip"))}>
                {tierOf("local").label}
            </span>
            <Button type="submit" density="compact" tone="accent" icon="plus" busy={busy()} disabled={!name().trim()}>
                {t("kanbanBoard.boards.create")}
            </Button>
        </form>
    );
}

export function KanbanBoardsPanel(props: { s: KanbanSectionState }): JSX.Element {
    const s = props.s;
    const tick = useTick(1000);
    const now = createMemo(() => (tick(), Date.now()));
    return (
        <section class="kanban-boards" aria-label={t("kanbanBoard.picker.boards")}>
            <div class="kanban-boards__head">
                <strong>{t("kanbanBoard.picker.boards")}</strong>
                <CloseButton label={t("kanbanBoard.boards.close")} onClick={() => s.setManaging(false)} />
            </div>
            <ul class="kanban-boards__list">
                <Key each={s.boards()} by={(b) => b.id}>
                    {(b) => <BoardRow s={s} b={b()} now={now()} />}
                </Key>
            </ul>
            <NewBoard s={s} />
        </section>
    );
}
