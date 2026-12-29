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
import { useShownNow } from "./kanban-shown-clock";
import type { KanbanAgent, KanbanBoardInfo } from "./kanban-types";

/** An agent a board can be limited to: what the list stores for it, what it reads as, and its name while it runs. */
export interface AgentChoice {
    value: string;
    label: string;
    name?: string;
}

/** Whether a board's entry is this agent: its stored value, or (saved before uids were) its name in any case. */
const isEntryOf = (c: AgentChoice, entry: string): boolean =>
    entry === c.value || entry.toLowerCase() === c.name?.toLowerCase();

/** The agents a board can be limited to: those running now, and any the board already names. */
export function agentChoices(
    running: readonly Pick<KanbanAgent, "name" | "uid" | "display">[],
    named: readonly string[],
    names: Readonly<Record<string, string>> = {}
): AgentChoice[] {
    const choices: AgentChoice[] = running.map((a) => ({ value: a.uid || a.name, label: a.display || a.name, name: a.name }));
    for (const entry of named) {
        if (!choices.some((c) => isEntryOf(c, entry))) choices.push({ value: entry, label: names[entry] ?? entry });
    }
    return choices.sort((a, b) => a.label.localeCompare(b.label));
}

/** The menu that limits a board to some agents: "All agents", or a tick on each that sees it. */
export function agentEntries(choices: readonly AgentChoice[], seen: readonly string[], onChange: (agents: string[]) => void): MenuEntry[] {
    const ticked = (c: AgentChoice) => seen.some((entry) => isEntryOf(c, entry));
    const toggle = (c: AgentChoice) => onChange(ticked(c) ? seen.filter((entry) => !isEntryOf(c, entry)) : [...seen, c.value]);
    return [
        { label: t("kanbanBoard.boards.allAgents"), type: "radio", checked: seen.length === 0, onSelect: () => onChange([]) },
        { label: "", divider: true },
        ...choices.map((c) => ({ label: c.label, type: "checkbox" as const, checked: ticked(c), onSelect: () => toggle(c) })),
    ];
}

function agentsWords(choices: readonly AgentChoice[], seen: readonly string[]): string {
    if (seen.length === 0) return t("kanbanBoard.boards.allAgents");
    if (seen.length > 2) return t("kanbanBoard.boards.nAgents", { n: seen.length });
    return seen.map((entry) => choices.find((c) => isEntryOf(c, entry))?.label ?? entry).join(", ");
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
    const choices = () => agentChoices(s.agents(), b().agents, b().agent_names);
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
                        {agentsWords(choices(), b().agents)}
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
    const now = createMemo(useShownNow(useTick(1000), s.visible));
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
