// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Messages panel: the incoming jekts of one agent pane, in a panel over the conversation, opened and closed by
 * the Messages button in the pane's header
 * (docs/specs/SPEC_JEKT_SIDE_PANEL_RESEARCH_AND_DESIGN_2026_11_04.md §5, refined in #28993 and #30050). Each
 * message is read from the pane's own document nodes and drawn with the same tags and metadata as its row in the
 * conversation. Messages that wait on the person sit above the list and never clear by being scrolled past.
 */

import {
    createEffect,
    createMemo,
    createSignal,
    For,
    on,
    onCleanup,
    Show,
    untrack,
    type Accessor,
    type JSX,
} from "solid-js";

import type { DocumentNode, JektMessageNode } from "@/app/agent-model/node-types";
import { usePaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { Button } from "@/app/element/ui/Button";
import { t } from "@/app/i18n/i18n";
import { Select } from "@/app/element/ui/inputs";
import { Pill } from "@/app/element/ui/Pill";
import { SidePanel } from "@/app/element/ui/SidePanel";
import { publishMessagesUnread } from "@/app/store/messages-unread";
import { openAuditAtMessage } from "@/app/view/audit/open-audit";
import { AttachmentStrip } from "../attachments/AttachmentStrip";
import { JektMeta, JektTags } from "../components/JektParts";
import { PreviewLines } from "../components/PreviewLines";
import { awaitingYou, dismissAwaiting } from "../hooks/useJektsAwaitingYou";
import { deliveredAt } from "../jekts-awaiting-you";
import { proseDoc, rawDoc } from "../preview-text/docs";
import { scrollMessagesTo } from "../scroll/one-way-flow";
import { publishHeaderButton } from "./messages-header";
import { claimForBlock } from "@/util/pane-claim";
import "./messages-panel.scss";
import {
    applyFilter,
    badgeText,
    isUnread,
    panelMessages,
    topSenders,
    unreadCount,
    type MessagesFilter,
} from "./messages-select";
import type { MessagesPanelControls } from "./messages-state";

/** How long the panel must be open on a focused window before its messages count as seen. */
export const SEEN_AFTER_MS = 1500;

/** Within this distance of the end, the list counts as at its tail and follows new messages. */
const TAIL_SLACK_PX = 24;

const timeOf = (ms: number): string => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

const firstLine = (text: string): string => text.split("\n").find((l) => l.trim()) ?? "";

interface MessagesPanelProps {
    blockId: string;
    controls: MessagesPanelControls;
    nodes: Accessor<readonly DocumentNode[]>;
    /** Scroll the conversation to a node. */
    jumpTo: (nodeId: string) => void;
    /** The pane's zoom: the panel scales with the conversation. */
    zoom: number;
}

/** The unread count, the waiting set and the list the panel and its header button both draw from. */
function createMessagesModel(props: MessagesPanelProps) {
    const messages = createMemo(() => panelMessages(props.nodes()));
    const waiting = createMemo(() => awaitingYou(props.blockId, props.nodes()));
    const waitingIds = createMemo(() => new Set(waiting().map((m) => m.id)));
    const unread = createMemo(() => unreadCount(messages(), props.controls.state().seen));
    return { messages, waiting, waitingIds, unread };
}

export function MessagesPanel(props: MessagesPanelProps): JSX.Element {
    // The model is made only while the panel is on: a pane that has not turned it on does none of its work.
    return (
        <Show when={props.controls.state().enabled}>
            <MessagesDock {...props} />
        </Show>
    );
}

function MessagesDock(props: MessagesPanelProps): JSX.Element {
    const model = createMessagesModel(props);
    const { controls } = props;
    let dock: HTMLDivElement | undefined;
    const close = () => {
        controls.patch({ open: false });
        // Back to the composer (the Messages button is a row of the pane's menu now), so the keyboard is not left on a
        // panel that is gone.
        queueMicrotask(() =>
            document
                .querySelector(`[data-blockid="${CSS.escape(props.blockId)}"]:not(.block-preview)`)
                ?.querySelector<HTMLElement>(".agent-input")
                ?.focus()
        );
    };
    publishHeaderButton(props.blockId, controls, model.unread, () => model.waiting().length > 0);
    // The Swarm row shows the same count (MessagesUnreadChip); it reads it from here.
    const countIsMine = claimForBlock("messages-unread", props.blockId);
    createEffect(() => publishMessagesUnread(props.blockId, { unread: model.unread(), needsYou: model.waiting().length > 0 }));
    onCleanup(() => countIsMine() && publishMessagesUnread(props.blockId, null));
    // Opened, the panel takes the keyboard: Esc then shuts it instead of reaching the pane. Not from under a text
    // field: a search that finds its match in a held message opens the panel while the person is still typing.
    // Keyed on the boolean: `state()` is a new object whenever the stored meta changes (`seen` moves while it is open).
    const isOpen = createMemo(() => controls.state().open);
    createEffect(() => {
        if (!isOpen()) return;
        const typing = document.activeElement;
        if (
            typing instanceof HTMLElement &&
            !dock?.contains(typing) &&
            typing.matches("input, textarea, [contenteditable]")
        )
            return;
        queueMicrotask(() => dock?.querySelector<HTMLElement>(".ui-side-panel__head button")?.focus());
    });
    // The opened panel lies over the conversation along the pane's right edge, like the Kanban's task drawer, so
    // opening it never moves the conversation. Closed, the dock holds nothing: the header button is the way in.
    return (
        <div
            ref={dock}
            class="messages-dock"
            // A listener on the element itself, not Solid's delegated one: a delegated handler cannot stop what
            // listens at the document (the pane's own Esc).
            on:keydown={(e) => {
                if (e.key !== "Escape" || !controls.state().open) return;
                e.stopPropagation();
                close();
            }}
            style={{ zoom: props.zoom }}
        >
            <Show when={controls.state().open}>
                <MessagesColumn {...props} model={model} onClose={close} />
            </Show>
        </div>
    );
}

type Model = ReturnType<typeof createMessagesModel>;

/**
 * The panel counts as read once it has been open on screen, in a focused window, for a moment. Messages that need the
 * person are tracked apart (the waiting set) and stay lit whatever is seen. Returns "Mark all read".
 */
function markSeenWhenRead(blockId: string, model: Model, controls: MessagesPanelControls): () => void {
    // A pane behind another tab, in a window tab not shown, or under a maximized pane stays mounted and reads nothing.
    const visibility = usePaneTabVisibility(blockId);
    const onScreen = createMemo(() => visibility() === "active");
    createEffect(() => {
        if (model.unread() === 0 || !onScreen()) return;
        let timer: ReturnType<typeof setTimeout> | undefined;
        // An unfocused window waits for its focus, then counts the moment again.
        const arm = () => {
            timer = setTimeout(() => {
                if (document.hasFocus()) controls.patch({ seen: Date.now() });
                else window.addEventListener("focus", arm, { once: true });
            }, SEEN_AFTER_MS);
        };
        arm();
        onCleanup(() => {
            clearTimeout(timer);
            window.removeEventListener("focus", arm);
        });
    });
    return () => controls.patch({ seen: Date.now() });
}

/**
 * How the list moves: it follows the tail while the reader is at it, counts what arrived below while the reader is
 * up the list (arrivals: the pane's messages, not what a filter shows), and scrolls to a message the conversation
 * asked for. Every move goes through scrollMessagesTo.
 */
function createListBehaviour(
    getList: () => HTMLElement | undefined,
    count: Accessor<number>,
    controls: MessagesPanelControls,
    onRequested: (nodeId: string) => void
) {
    const [newBelow, setNewBelow] = createSignal(0);
    let atTail = true;
    createEffect(
        on(count, (now, before) => {
            const list = getList();
            if (!list || before === undefined || now <= before) return;
            if (atTail) queueMicrotask(() => scrollMessagesTo(list, list.scrollHeight));
            else setNewBelow((n) => n + (now - before));
        })
    );
    // A click on a message's stub in the conversation: show it here, open.
    createEffect(
        on(
            () => controls.request(),
            (req) => {
                if (!req) return;
                // Handled once: a column that mounts again (closed to the rail, then reopened) must not replay it.
                controls.clearRequest();
                onRequested(req.nodeId);
                queueMicrotask(() => {
                    const list = getList();
                    const row = list?.querySelector<HTMLElement>(`[data-msg-id="${CSS.escape(req.nodeId)}"]`);
                    if (list && row) scrollMessagesTo(list, row.offsetTop, "smooth");
                });
            }
        )
    );
    const onScroll = () => {
        const list = getList();
        if (!list) return;
        atTail = list.scrollHeight - list.scrollTop - list.clientHeight <= TAIL_SLACK_PX;
        if (atTail) setNewBelow(0);
    };
    return {
        newBelow,
        onScroll,
        toTail: () => {
            const list = getList();
            if (list) scrollMessagesTo(list, list.scrollHeight, "smooth");
        },
    };
}

function MessagesColumn(props: MessagesPanelProps & { model: Model; onClose: () => void }): JSX.Element {
    const { model, controls } = props;
    const [filter, setFilter] = createSignal<MessagesFilter>("all");
    const [opened, setOpened] = createSignal<ReadonlySet<string>>(new Set());
    let list: HTMLElement | undefined;

    const visible = createMemo(() =>
        applyFilter(model.messages(), filter(), { seen: controls.state().seen, waiting: model.waitingIds() })
    );
    const filterOptions = createMemo(() => [
        { value: "all", label: t("messagesPanel.all") },
        { value: "needs-me", label: t("messagesPanel.needsMe") },
        { value: "unread", label: t("messagesPanel.unread") },
        ...topSenders(model.messages()).map((from) => ({ value: `from:${from}`, label: from })),
    ]);

    const toggle = (id: string) =>
        setOpened((prev) => {
            const next = new Set(prev);
            if (!next.delete(id)) next.add(id);
            return next;
        });

    const markAllRead = markSeenWhenRead(props.blockId, model, controls);
    const moves = createListBehaviour(
        () => list,
        () => model.messages().length,
        controls,
        (nodeId) => {
            setFilter("all");
            setOpened((prev) => new Set(prev).add(nodeId));
        }
    );

    // A filter changes what the list holds and where it sits, and no scroll event says so: look again.
    createEffect(on(filter, () => queueMicrotask(moves.onScroll), { defer: true }));

    return (
        <SidePanel
            class="messages-panel"
            label={t("messagesPanel.title")}
            title={
                <>
                    {t("messagesPanel.title")}
                    <Show when={model.unread() > 0}>
                        {" "}
                        <Pill tone="accent">{badgeText(model.unread())}</Pill>
                    </Show>
                </>
            }
            onClose={props.onClose}
        >
            <Show when={model.waiting().length > 0}>
                <NeedsYou
                    waiting={model.waiting()}
                    onShow={props.jumpTo}
                    onDismiss={() => dismissAwaiting(props.blockId, untrack(model.waiting))}
                />
            </Show>
            <div class="messages-panel__tools">
                <Select
                    density="compact"
                    ariaLabel={t("messagesPanel.show")}
                    value={filter()}
                    options={filterOptions()}
                    onChange={(v) => setFilter(v as MessagesFilter)}
                />
                <Button variant="link" disabled={model.unread() === 0} onClick={markAllRead}>
                    {t("messagesPanel.markAllRead")}
                </Button>
            </div>
            <ul class="messages-panel__list" ref={(el) => (list = el)} onScroll={moves.onScroll}>
                <For each={visible()} fallback={<li class="messages-panel__empty">{t("messagesPanel.none")}</li>}>
                    {(m) => (
                        <MessageRow
                            node={m}
                            open={opened().has(m.id)}
                            unread={isUnread(m, controls.state().seen)}
                            needsYou={model.waitingIds().has(m.id)}
                            onToggle={() => toggle(m.id)}
                            // A message the conversation does not show has no row to jump to.
                            onShow={controls.hidden(m) ? undefined : () => props.jumpTo(m.id)}
                        />
                    )}
                </For>
            </ul>
            <Show when={moves.newBelow() > 0}>
                <Button class="messages-panel__new" tone="accent" icon="arrow-down" onClick={moves.toTail}>
                    {t("messagesPanel.newBelow", { count: moves.newBelow() })}
                </Button>
            </Show>
        </SidePanel>
    );
}

/** Above the list: what waits on the person, with the same Dismiss as the card above the composer. */
function NeedsYou(props: {
    waiting: readonly JektMessageNode[];
    onShow: (nodeId: string) => void;
    onDismiss: () => void;
}): JSX.Element {
    const newest = () => props.waiting[props.waiting.length - 1];
    return (
        <section class="messages-panel__needs" aria-label={t("messagesPanel.needsYou")}>
            <strong>{t("messagesPanel.needsYou")}</strong>
            <span>
                {t("messagesPanel.sensitive", { from: newest().from })}
                <Show when={props.waiting.length > 1}> {t("messagesPanel.earlier", { count: props.waiting.length - 1 })}</Show>
            </span>
            <div class="messages-panel__needs-actions">
                <Button variant="link" onClick={() => props.onShow(newest().id)}>
                    {t("messagesPanel.showMessage")}
                </Button>
                <Button variant="link" onClick={props.onDismiss}>
                    {t("messagesPanel.dismiss")}
                </Button>
            </div>
        </section>
    );
}

function MessageRow(props: {
    node: JektMessageNode;
    open: boolean;
    unread: boolean;
    needsYou: boolean;
    onToggle: () => void;
    onShow?: () => void;
}): JSX.Element {
    const bodyDoc = createMemo(() => proseDoc(props.node.message));
    const rawPayload = createMemo(() => rawDoc(props.node.raw));
    return (
        <li
            class="messages-row"
            classList={{ "messages-row--unread": props.unread, "messages-row--needs": props.needsYou }}
            data-msg-id={props.node.id}
        >
            <Button variant="row" class="messages-row__head" pressed={props.open} onClick={props.onToggle}>
                <span class="messages-row__from">{props.node.from}</span>
                <Show when={props.unread}>
                    <span class="messages-row__dot" role="img" aria-label={t("messagesPanel.unread")} />
                </Show>
                <time class="messages-row__time">{timeOf(props.node.timestamp)}</time>
            </Button>
            <Show
                when={props.open}
                fallback={
                    <>
                        <div class="messages-row__peek">{firstLine(props.node.message)}</div>
                        <div class="messages-row__tags">
                            <JektTags node={props.node} />
                        </div>
                    </>
                }
            >
                <div class="messages-row__tags">
                    <JektTags node={props.node} />
                </div>
                <Show when={props.node.attachments?.length}>
                    <AttachmentStrip attachments={props.node.attachments!} />
                </Show>
                <div class="messages-row__body">
                    <PreviewLines doc={bodyDoc()} linkify />
                </div>
                <JektMeta node={props.node} />
                <details class="messages-row__raw">
                    <summary>{t("messagesPanel.raw")}</summary>
                    <div class="messages-row__raw-body">
                        <PreviewLines doc={rawPayload()} />
                    </div>
                </details>
                <div class="messages-row__actions">
                    <Show when={props.onShow}>
                        {(show) => (
                            <Button variant="link" onClick={show()}>
                                {t("messagesPanel.showInConversation")}
                            </Button>
                        )}
                    </Show>
                    {/* The Audit's row of this message is found by the marker's MSGID, so a message without one has none. */}
                    <Show when={props.node.msgId}>
                        {(msgId) => (
                            <Button variant="link" opens onClick={() => void openAuditAtMessage(msgId(), deliveredAt(props.node))}>
                                {t("messagesPanel.openAudit")}
                            </Button>
                        )}
                    </Show>
                </div>
            </Show>
        </li>
    );
}
