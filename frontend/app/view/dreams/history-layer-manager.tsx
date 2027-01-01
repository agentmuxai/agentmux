// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// HistoryLayerManager: Memory → History (docs/specs/SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md §5.7): what the
// history dream understood of one agent's finished conversations, as its topics, its entries (each with the words it stands
// on and where they were said) and the passes that wrote them. Reading it is free; a pass can be undone, and it is where the
// person is asked, once, whether conversations may be read at all (they go to a model, so it is off until they say yes).
// Opening it calls no model.
// reactive-coverage: one-shot the layer changes at most once a night, so the view reads it when it opens, when the agent changes
// and on Refresh

import { createEffect, createMemo, createSignal, For, Show, type JSX } from "solid-js";
import { Button, ConfirmPanel, EmptyState, Notice, PaneBody, PaneScroll, Pill, SectionHeader, Select } from "@/app/element/ui";
import { formatLocale, t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { useAgentDefinitions } from "@/app/view/agent/components/agent-definition-hooks";
import { startOpening } from "@/app/view/agent/history/history-opening";
import { makeHistoryAt } from "@/app/view/agent/history/history-start-at";
import { openOrFocusHistoryTab } from "@/app/view/agent/open-history-tab";
import { countText } from "./dream-metrics-model";
import { errorText } from "./dreams-model";
import { blockerOf, entriesOf, kindLabelKey, parseLayer, rangeText, topicName, type HistoryAnswer, type HistoryEntry, type HistoryPass } from "./history-layer-model";
import { LessonsAsk } from "./history-lessons-ask";
import "./history-layer-manager.scss";

const topicClass = (active: boolean): string => (active ? "history-topic is-active" : "history-topic");

const when = (ms: number): string => (ms > 0 ? new Date(ms).toLocaleString(formatLocale()) : "");

/** The first characters of a session's id: enough to tell sessions apart in a line. */
const shortSession = (id: string): string => id.slice(0, 8);

/** The agent whose layer is on screen, as its conversation is opened. */
type LayerAgent = { id: string; name: string; provider?: string };

function EntryLine(props: { entry: HistoryEntry; topic: string; blockId: string; agent: LayerAgent }): JSX.Element {
    const e = () => props.entry;
    const [opening, setOpening] = createSignal(false);
    const [openFailed, setOpenFailed] = createSignal<string | null>(null);
    const open = async () => {
        // Read once: another agent's layer can arrive while the place is looked up, and the click was on this one's.
        const agent = props.agent;
        const newest = startOpening(props.blockId);
        setOpening(true);
        setOpenFailed(null);
        try {
            const loc = await RpcApi.HistoryEntryLocationCommand(TabRpcClient, {
                definition_id: agent.id,
                session_id: e().session_id,
                first_pos: e().first_pos,
                last_pos: e().last_pos,
            });
            if (!newest()) return;
            await openOrFocusHistoryTab({
                currentBlockId: props.blockId,
                agentId: agent.id,
                provider: agent.provider,
                agentName: agent.name,
                at: makeHistoryAt({ at_byte: loc.at_byte, ...(loc.zone ? { zone: loc.zone } : {}) }),
            });
        } catch (err) {
            setOpenFailed(errorText(err));
        } finally {
            setOpening(false);
        }
    };
    return (
        <li class="history-entry">
            <div class="history-entry-head">
                <Pill>{t(kindLabelKey(e().kind))}</Pill>
                <Show when={props.topic}>
                    <span class="history-entry-topic">{props.topic}</span>
                </Show>
                <span class="history-entry-when">{when(e().created_at_ms)}</span>
            </div>
            <p class="history-entry-text">{e().text}</p>
            <blockquote class="history-quote">{e().quote}</blockquote>
            <span class="history-link">{t("memory.history.link", { range: rangeText(e()), session: shortSession(e().session_id) })}</span>
            <Show when={props.blockId && props.agent.id}>
                <Button variant="link" density="compact" busy={opening()} onClick={open}>
                    {t("history.agents.openConversation")}
                </Button>
            </Show>
            <Show when={openFailed()}>
                <span class="history-failed" role="status">
                    {t("memory.history.openFailed", { error: openFailed() })}
                </span>
            </Show>
        </li>
    );
}

function PassLine(props: {
    pass: HistoryPass;
    onUndo: (pass: HistoryPass) => Promise<string | null>;
}): JSX.Element {
    const p = () => props.pass;
    const [asking, setAsking] = createSignal(false);
    const [failed, setFailed] = createSignal<string | null>(null);
    const ask = () => {
        setFailed(null);
        setAsking(true);
    };
    const confirm = async (): Promise<void> => {
        setFailed(null);
        const error = await props.onUndo(p());
        setFailed(error);
        if (!error) setAsking(false);
    };
    return (
        <li class="history-pass">
            <span class="history-pass-when">{when(p().at_ms)}</span>
            <span>{t("memory.history.pass.line", { done: p().done, chunks: p().chunks, entries: p().entries, dropped: p().dropped })}</span>
            <Show when={p().failed > 0}>
                <Pill tone="error">{t("memory.history.pass.failed", { count: p().failed })}</Pill>
            </Show>
            <Show when={p().held > 0}>
                <Pill tone="warn">{t("memory.history.pass.held", { count: p().held })}</Pill>
            </Show>
            <span class="history-pass-tokens">{t("memory.dreams.tokens", { input: countText(p().input_tokens), output: countText(p().output_tokens) })}</span>
            <Show
                when={!p().undone}
                fallback={<Pill tone="neutral">{t("memory.history.pass.undone")}</Pill>}
            >
                <Show when={!asking()}>
                    <Button density="compact" disabled={p().entries === 0} onClick={ask}>
                        {t("memory.history.pass.undo")}
                    </Button>
                </Show>
            </Show>
            <Show when={asking()}>
                <ConfirmPanel
                    class="history-pass-undo"
                    title={t("memory.history.pass.undoTitle")}
                    confirmLabel={t("memory.history.pass.undoConfirm")}
                    cancelLabel={t("memory.history.pass.undoCancel")}
                    destructive
                    onConfirm={confirm}
                    onCancel={() => setAsking(false)}
                >
                    {t("memory.history.pass.undoText", { count: p().entries })}
                    <Show when={failed()}>
                        <span class="history-failed">{t("memory.history.pass.undoFailed", { error: failed() })}</span>
                    </Show>
                </ConfirmPanel>
            </Show>
        </li>
    );
}

/**
 * The one place the person is asked whether conversations may be read: the app's own in-pane confirm panel (never a window),
 * with the answer to "what does yes do" under the question. "Not now" puts it away until the person asks for it again.
 */
function Ask(props: { answer: HistoryAnswer; failed: string | null; later: boolean; onTurnOn: () => Promise<void>; onLater: (later: boolean) => void }): JSX.Element {
    const blocker = () => blockerOf(props.answer);
    return (
        <Show
            when={blocker()}
            fallback={
                <Show
                    when={!props.later}
                    fallback={
                        <Button density="compact" onClick={() => props.onLater(false)}>
                            {t("memory.history.off.reopen")}
                        </Button>
                    }
                >
                    <ConfirmPanel
                        title={t("memory.history.off.title")}
                        confirmLabel={t("memory.history.off.turnOn")}
                        cancelLabel={t("memory.history.off.later")}
                        onConfirm={props.onTurnOn}
                        onCancel={() => props.onLater(true)}
                    >
                        {t("memory.history.off.text")}
                        <Show when={props.failed}>
                            <span class="history-failed">{t("memory.history.off.failed", { error: props.failed })}</span>
                        </Show>
                    </ConfirmPanel>
                </Show>
            }
        >
            <Notice tone="warning" title={t("memory.history.blocked.title")}>
                {t(blocker() === "dreams" ? "memory.history.blocked.dreams" : "memory.history.blocked.route")}
            </Notice>
        </Show>
    );
}

/** What the layer holds: the topic index beside the entries, and the passes under them. */
function Layer(props: {
    answer: HistoryAnswer;
    shown: HistoryEntry[];
    topic: string | null;
    quiet: boolean;
    blockId: string;
    agent: LayerAgent;
    onTopic: (id: string | null) => void;
    onUndo: (pass: HistoryPass) => Promise<string | null>;
}): JSX.Element {
    const a = () => props.answer;
    return (
        <>
            <Show when={props.quiet && a().entries.length === 0 && a().history_on}>
                <EmptyState icon="comments">{t("memory.history.empty")}</EmptyState>
            </Show>
            <Show when={a().entries.length > 0}>
                <div class="history-layout">
                    <ul class="history-topics" aria-label={t("memory.history.topics")}>
                        <li>
                            <Button variant="row" class={topicClass(props.topic === null)} onClick={() => props.onTopic(null)}>
                                {t("memory.history.allTopics")}
                            </Button>
                        </li>
                        <For each={a().topics}>
                            {(tp) => (
                                <li>
                                    <Button variant="row" class={topicClass(props.topic === tp.id)} title={tp.description} onClick={() => props.onTopic(tp.id)}>
                                        <span class="history-topic-name">{tp.name}</span>
                                        <span class="history-topic-count">{tp.entries}</span>
                                    </Button>
                                </li>
                            )}
                        </For>
                    </ul>
                    <ul class="history-entries">
                        <For each={props.shown}>
                            {(e) => (
                                <EntryLine entry={e} topic={topicName(a(), e.topic_id)} blockId={props.blockId} agent={props.agent} />
                            )}
                        </For>
                    </ul>
                </div>
            </Show>
            <Show when={a().passes.length > 0}>
                <h3 class="history-heading">{t("memory.history.passes")}</h3>
                <ul class="history-passes">
                    <For each={a().passes}>{(p) => <PassLine pass={p} onUndo={props.onUndo} />}</For>
                </ul>
            </Show>
        </>
    );
}

/** Whose layer to read, and Refresh. */
function LayerControls(props: {
    agents: LayerAgent[];
    agentId: string;
    loading: boolean;
    embedded: boolean;
    onAgent: (id: string) => void;
    onRefresh: () => void;
}): JSX.Element {
    return (
        <>
            <Show when={props.agents.length > 0}>
                <Select
                    density="compact"
                    ariaLabel={t("memory.history.agent")}
                    value={props.agentId}
                    options={props.agents.map((a) => ({ value: a.id, label: a.name }))}
                    onChange={props.onAgent}
                />
            </Show>
            <Button density="compact" busy={props.loading} disabled={!props.agentId} title={t("memory.history.refreshTip")} onClick={props.onRefresh}>
                {t("memory.history.refresh")}
            </Button>
            <Show when={props.embedded}>
                <span class="history-compact-note">{t("memory.history.summary")}</span>
            </Show>
        </>
    );
}

/** A setting the person turns on from a question in this view: sets it, reads the layer again, and keeps why it failed. */
function useTurnOn(key: string, reload: () => Promise<void>): [() => string | null, () => Promise<void>] {
    const [failed, setFailed] = createSignal<string | null>(null);
    const turnOn = async (): Promise<void> => {
        setFailed(null);
        try {
            await RpcApi.SetConfigCommand(TabRpcClient, { [key]: true });
            await reload();
        } catch (e) {
            setFailed(errorText(e));
        }
    };
    return [failed, turnOn];
}

/** The history layer's state, load, on/off setters and filtered entries, shared by the standalone and embedded views. */
function createHistoryLayerState() {
    const [agents] = useAgentDefinitions();
    const mine = createMemo(() =>
        agents()
            .filter((a) => a.is_seeded === 0)
            .map((a) => ({ id: a.id, name: a.name || a.slug || a.id, provider: a.provider }))
            .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }))
    );
    const [agentId, setAgentId] = createSignal("");
    const [answer, setAnswer] = createSignal<HistoryAnswer | null>(null);
    const [loading, setLoading] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const [topic, setTopic] = createSignal<string | null>(null);
    const [later, setLater] = createSignal(false);
    const [lessonsLater, setLessonsLater] = createSignal(false);
    // Only the newest request's answer is kept: an agent changed twice quickly must not end on the first one's.
    let latest = 0;

    const load = (id: string): Promise<void> => {
        const mine = ++latest;
        setLoading(true);
        setError(null);
        return RpcApi.HistoryLayerCommand(TabRpcClient, { agent_id: id })
            .then(
                (r) => {
                    if (mine === latest) setAnswer(parseLayer(r.answer));
                },
                (e) => {
                    if (mine === latest) setError(errorText(e));
                }
            )
            .finally(() => {
                if (mine === latest) setLoading(false);
            });
    };

    // Undo is the layer's one write: the pass's versions are marked undone, then the layer is read again. It belongs to the
    // answer on screen, not to the agent picker: a selection made while the write is in flight keeps its own answer.
    const undoPass = async (pass: HistoryPass): Promise<string | null> => {
        const id = answer()?.agent.id ?? "";
        if (!id) return "the history is not loaded";
        try {
            await RpcApi.HistoryUndoPassCommand(TabRpcClient, { agent_id: id, pass_id: pass.pass_id });
            if (agentId() === id) await load(id);
            return null;
        } catch (e) {
            return errorText(e);
        }
    };

    // The first agent is shown until the person picks another.
    createEffect(() => {
        if (!agentId() && mine().length > 0) setAgentId(mine()[0].id);
    });
    createEffect(() => {
        const id = agentId();
        if (!id) return;
        setTopic(null);
        void load(id);
    });

    const [turnFailed, turnOn] = useTurnOn("dreams:history", () => load(agentId()));
    const [lessonsFailed, turnOnLessons] = useTurnOn("dreams:lessons", () => load(agentId()));

    const shown = createMemo(() => {
        const a = answer();
        return a ? entriesOf(a, topic()) : [];
    });
    // Whose layer is on screen: the answer's agent, not the picker's, which can be ahead of it while a read runs or after one failed.
    const shownAgent = createMemo((): LayerAgent => {
        const { id, name } = answer()?.agent ?? { id: "", name: "" };
        const known = mine().find((a) => a.id === id);
        return { id, name: known?.name ?? name, provider: known?.provider };
    });
    return {
        mine,
        agentId,
        setAgentId,
        answer,
        loading,
        error,
        topic,
        setTopic,
        later,
        setLater,
        lessonsLater,
        setLessonsLater,
        load,
        turnFailed,
        turnOn,
        lessonsFailed,
        turnOnLessons,
        undoPass,
        shown,
        shownAgent,
    };
}

export function HistoryLayerManager(props: { embedded?: boolean; paneBlockId?: string } = {}): JSX.Element {
    const {
        mine,
        agentId,
        setAgentId,
        answer,
        loading,
        error,
        topic,
        setTopic,
        later,
        setLater,
        lessonsLater,
        setLessonsLater,
        load,
        turnFailed,
        turnOn,
        lessonsFailed,
        turnOnLessons,
        undoPass,
        shown,
        shownAgent,
    } = createHistoryLayerState();

    const controls = (embedded: boolean) => (
        <LayerControls agents={mine()} agentId={agentId()} loading={loading()} embedded={embedded} onAgent={setAgentId} onRefresh={() => load(agentId())} />
    );
    const content = (embedded: boolean) => (
        <>
            <Show when={!embedded}>
                <p class="history-explainer">{t("memory.history.explainer")}</p>
            </Show>
            <Show when={error()}>
                <Notice tone="danger">{t("memory.history.loadError", { error: error() })}</Notice>
            </Show>
            <Show when={answer()}>
                {(a) => (
                    <Show when={!a().history_on || blockerOf(a())}>
                        <Ask answer={a()} failed={turnFailed()} later={later()} onTurnOn={turnOn} onLater={setLater} />
                    </Show>
                )}
            </Show>
            <Show when={answer()}>
                {(a) => (
                    <Show when={a().history_on && !blockerOf(a()) && !a().lessons_on}>
                        <LessonsAsk failed={lessonsFailed()} later={lessonsLater()} onTurnOn={turnOnLessons} onLater={setLessonsLater} />
                    </Show>
                )}
            </Show>
            <Show when={mine().length === 0}>
                <EmptyState icon="comments">{t("memory.history.noAgents")}</EmptyState>
            </Show>
            <Show when={answer()}>
                {(a) => (
                    <Layer
                        answer={a()}
                        shown={shown()}
                        topic={topic()}
                        quiet={!loading() && !error()}
                        blockId={props.paneBlockId ?? ""}
                        agent={shownAgent()}
                        onTopic={setTopic}
                        onUndo={undoPass}
                    />
                )}
            </Show>
        </>
    );

    if (props.embedded) {
        return (
            <div class="history-manager history-manager--embedded">
                <div class="history-header history-header--embedded">{controls(true)}</div>
                {content(true)}
            </div>
        );
    }
    return (
        <PaneBody class="history-manager">
            <SectionHeader class="history-header" title={t("memory.history.title")} count={answer()?.entries_total}>
                {controls(false)}
            </SectionHeader>
            <PaneScroll>{content(false)}</PaneScroll>
        </PaneBody>
    );
}

HistoryLayerManager.displayName = "HistoryLayerManager";
