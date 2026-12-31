// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status bar's Factory item (docs/specs/SPEC_FACTORY_STATUS_BAR_PILL_2026_12_30.md): nothing with no factory;
 * otherwise the most pressing thing that is true of them all. A narrow bar keeps the icon, whose shape says which state
 * it is, and the number (factory-status.scss). A click opens a panel with each factory's tasks, and links to them.
 */
import { createEffect, createMemo, createSignal, For, on, Show, type JSX } from "solid-js";

import { openDestination } from "@/app/deeplinks/open";
import { AnchoredPopover } from "@/app/element/anchored-popover";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import {
    FACTORY_STATES,
    factoryLines,
    openFactoryWork,
    useFactoryBoards,
    type FactoryLines,
    type FactoryState,
} from "@/app/view/factory/factory-status";
import { useFactoryWorkItems } from "@/app/view/factory/factory-work-data";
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

function FactoryBlock(props: { factory: FactoryLines; close: () => void }): JSX.Element {
    const slug = () => props.factory.board.slug;
    const more = () => props.factory.lines.length - SHOWN;
    const go = (open: () => unknown) => {
        props.close();
        void open();
    };
    return (
        <div class="status-factory-panel__factory">
            <div class="status-factory-panel__name">{props.factory.board.name}</div>
            <Show when={props.factory.lines.length > 0} fallback={<div class="status-factory-panel__nothing">{t("statusbar.factory.nothing")}</div>}>
                <For each={props.factory.lines.slice(0, SHOWN)}>
                    {(line) => (
                        <Button
                            density="compact"
                            tone="quiet"
                            class="status-factory-panel__line"
                            onClick={() => go(() => openDestination(`agentmux://kanban/board/${slug()}/task/${line.item.task.card.num}`, PERSON))}
                        >
                            <span class="status-factory-panel__title">{line.item.task.title}</span>
                            <span class={`status-factory-panel__state status-factory--${line.state}`}>{lineWords(line.state)}</span>
                        </Button>
                    )}
                </For>
                <Show when={more() > 0}>
                    <Button density="compact" tone="quiet" class="status-factory-panel__line" onClick={() => go(() => openFactoryWork(slug()))}>
                        {t("statusbar.factory.more", { n: String(more()) })}
                    </Button>
                </Show>
            </Show>
        </div>
    );
}

export const FactoryStatus = (): JSX.Element => {
    const boards = useFactoryBoards();
    const work = useFactoryWorkItems(
        boards,
        () => "24h",
        () => true
    );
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
    const label = () => t("statusbar.factory.label", { state: top() ? words() : t("statusbar.factory.quiet") });
    const present = createMemo(() => boards().length > 0 && work.items() !== null);
    createEffect(on(present, refitStatusBar, { defer: true }));

    const [open, setOpen] = createSignal(false);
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
                        <For each={factories()}>{(factory) => <FactoryBlock factory={factory} close={close} />}</For>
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
