// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status bar's Factory item (docs/specs/SPEC_FACTORY_STATUS_BAR_PILL_2026_12_30.md): nothing with no factory, else
 * the most pressing thing true of them all, and a panel that leads to the tasks.
 */
import { createEffect, createMemo, createSignal, For, on, Show, type Accessor, type JSX } from "solid-js";

import { openDestination } from "@/app/deeplinks/open";
import { AnchoredPopover } from "@/app/element/anchored-popover";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import {
    FACTORY_STATES,
    factoryLines,
    openFactoryWork,
    STATUS_POLL_MS,
    useFactoryBoards,
    useWindowSeen,
    type FactoryLine,
    type FactoryState,
} from "@/app/view/factory/factory-status";
import { useFactoryWorkItems } from "@/app/view/factory/factory-work-data";
import type { KanbanBoardInfo } from "@/app/view/kanban/kanban-types";
import { refitStatusBar } from "./status-bar-fit";
import { StatusChip } from "./StatusChip";
import "./factory-status.scss";

/** The tasks a factory lists before "and N more". */
const SHOWN = 5;

const ICONS: Record<FactoryState, string> = { waiting: "circle-question", stopped: "triangle-exclamation", working: "industry" };

const PERSON = { source: { kind: "person", via: "click" } } as const;

function countWords(state: FactoryState, n: number): string {
    const values = { n: String(n) };
    if (state === "waiting") return t("statusbar.factory.waiting", values);
    if (state === "stopped") return t("statusbar.factory.stopped", values);
    return t("statusbar.factory.working", values);
}

function lineWords(state: FactoryState): string {
    if (state === "waiting") return t("statusbar.factory.lineWaiting");
    if (state === "stopped") return t("statusbar.factory.lineStopped");
    return t("statusbar.factory.lineWorking");
}

/** One task's line. Kept while its task is listed, so a re-read leaves the keyboard focus where it is. */
function TaskLine(props: { line: Accessor<FactoryLine | undefined>; open: (num: number) => void }): JSX.Element {
    const words = () => {
        const line = props.line();
        return line ? lineWords(line.state) : "";
    };
    return (
        <Button density="compact" tone="quiet" class="status-factory-panel__line" onClick={() => props.open(props.line()!.item.task.card.num)}>
            <span class="status-factory-panel__title">{props.line()?.item.task.title}</span>
            <span class={`status-factory-panel__state status-factory--${props.line()?.state}`}>{words()}</span>
        </Button>
    );
}

function FactoryBlock(props: { board: KanbanBoardInfo; lines: Accessor<FactoryLine[]>; unread: boolean; close: () => void }): JSX.Element {
    const more = () => props.lines().length - SHOWN;
    // By task id, a value that stays the same across reads.
    const ids = createMemo(() => props.lines().slice(0, SHOWN).map((line) => line.item.task.id));
    const go = (open: () => unknown) => {
        props.close();
        void open();
    };
    const openTask = (num: number) => go(() => openDestination(`agentmux://kanban/board/${props.board.slug}/task/${num}`, PERSON));
    return (
        <div class="status-factory-panel__factory">
            <div class="status-factory-panel__name">{props.board.name}</div>
            <For each={ids()}>{(id) => <TaskLine line={() => props.lines().find((line) => line.item.task.id === id)} open={openTask} />}</For>
            <Show when={more() > 0}>
                <Button density="compact" tone="quiet" class="status-factory-panel__line" onClick={() => go(() => openFactoryWork(props.board.slug))}>
                    {t("statusbar.factory.more", { n: String(more()) })}
                </Button>
            </Show>
            {/* Not said of tasks that could not be read. */}
            <Show when={props.lines().length === 0 && !props.unread}>
                <div class="status-factory-panel__nothing">{t("statusbar.factory.nothing")}</div>
            </Show>
        </div>
    );
}

/** Whether the panel is open: closed when the item goes, and the bar fitted again when it comes or goes. */
function usePanelOpen(present: Accessor<boolean>) {
    const [open, setOpen] = createSignal(false);
    createEffect(
        on(
            present,
            (now) => {
                if (!now) setOpen(false);
                refitStatusBar();
            },
            { defer: true }
        )
    );
    return [open, setOpen] as const;
}

export const FactoryStatus = (): JSX.Element => {
    const seen = useWindowSeen();
    const boards = useFactoryBoards(seen);
    const work = useFactoryWorkItems(boards, () => "24h", seen, STATUS_POLL_MS);
    const factories = createMemo(() => factoryLines(boards(), work.items() ?? [], work.now()));
    const top = createMemo(() => {
        const lines = factories().flatMap((factory) => factory.lines);
        const state = FACTORY_STATES.find((s) => lines.some((line) => line.state === s));
        return state ? { state, n: lines.filter((line) => line.state === state).length } : null;
    });
    const words = () => {
        const found = top();
        return found ? countWords(found.state, found.n) : t("statusbar.factory.name");
    };
    const quiet = () => (work.error() ? t("statusbar.factory.unreadState") : t("statusbar.factory.quiet"));
    const state = () => {
        if (!top()) return quiet();
        return work.error() ? t("statusbar.factory.stale", { state: words() }) : words();
    };
    const label = () => t("statusbar.factory.label", { state: state() });
    // Nothing is said until the factories' own tasks have been read, or reading them failed.
    const present = createMemo(() => boards().length > 0 && (work.readFrom() > 0 || work.error() !== ""));
    const linesOf = (slug: string) => factories().find((factory) => factory.board.slug === slug)?.lines ?? [];
    const [open, setOpen] = usePanelOpen(present);
    let anchor: HTMLSpanElement | undefined;
    let body: HTMLDivElement | undefined;
    const close = () => void setOpen(false);

    return (
        <Show when={present()}>
            <span ref={(el) => (anchor = el)} class="status-factory-anchor">
                <StatusChip
                    class="status-factory"
                    onClick={() => setOpen(!open())}
                    data-tip={label()}
                    aria-label={label()}
                    aria-haspopup="dialog"
                    aria-expanded={open()}
                    data-testid="status-factory"
                >
                    <i
                        class={`fa-solid fa-${ICONS[top()?.state ?? "working"]} status-icon status-factory--${top()?.state ?? "quiet"}`}
                        aria-hidden="true"
                    />
                    <span class="status-factory-words">{words()}</span>
                    <Show when={top()}>
                        {(found) => (
                            <span class="status-factory-count" aria-hidden="true">
                                {found().n}
                            </span>
                        )}
                    </Show>
                </StatusChip>
            </span>
            <Show when={open()}>
                <AnchoredPopover
                    anchor={anchor!}
                    class="status-factory-panel"
                    placement="top-end"
                    fitHeight
                    onDismiss={(reason) => {
                        close();
                        if (reason === "escape") anchor?.querySelector("button")?.focus();
                    }}
                    onShown={() => body?.querySelector("button")?.focus()}
                    role="dialog"
                    aria-label={t("statusbar.factory.panel")}
                >
                    <div ref={(el) => (body = el)} class="status-factory-panel__body">
                        <Show when={work.error()}>
                            <div class="status-factory-panel__unread status-factory--stopped">{t("statusbar.factory.unread")}</div>
                        </Show>
                        <For each={boards()}>
                            {(board) => <FactoryBlock board={board} lines={() => linesOf(board.slug)} unread={work.error() !== ""} close={close} />}
                        </For>
                        <Button
                            density="compact"
                            icon="industry"
                            onClick={() => {
                                close();
                                void openDestination("agentmux://factory", PERSON);
                            }}
                        >
                            {t("statusbar.factory.open")}
                        </Button>
                    </div>
                </AnchoredPopover>
            </Show>
        </Show>
    );
};

FactoryStatus.displayName = "FactoryStatus";
