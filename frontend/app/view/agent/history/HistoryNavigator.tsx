// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Agent History reader's navigation (SPEC_WARDEN_HISTORY_SECTION_2026_10_18.md
 * phase 2): which conversation it shows (the current one, or one archived by
 * "New conversation"), how many sessions that conversation holds, and a jump to
 * a session's end or a date. A jump shows the conversation up to that point,
 * at the bottom as the reader always opens; "Show newer" pages forward from
 * there, and "Back to latest" returns to following the conversation.
 */

import { createEffect, createMemo, createSignal, on, Show, type Accessor, type JSX } from "solid-js";

import { Button, Select, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AgentArchiveRow } from "@/types/rpc/AgentArchiveRow";
import type { HistorySession } from "@/types/rpc/HistorySession";
import type { HistorySessionPart } from "@/types/rpc/HistorySessionPart";

import "./history-navigator.scss";

export type HistoryMode = "live" | "jumped" | "archive";

export interface HistoryNavigatorProps {
    /** The agent's definition id; without one there is nothing to list. */
    agentId?: string;
    /** The block the reader reads through (its `agentId` names the agent). */
    readBlockId: string;
    mode: Accessor<HistoryMode>;
    archiveZone: Accessor<string | null>;
    /** Lines below what is loaded: "Show newer" has something to show. */
    hasNewer: Accessor<boolean>;
    /** Lines above what is loaded: "Show older" has something to show. */
    hasOlder?: Accessor<boolean>;
    onOpenArchive: (zone: string | null) => void;
    /** A place was picked whose line must be found first. Answers whether it is still the newest one asked for. */
    onPick: () => () => boolean;
    /** Show the conversation up to line `line`. */
    onJump: (line: number) => void;
    onShowNewer: () => void;
    onShowOlder?: () => void;
    onLatest: () => void;
}

const CURRENT = "";
/** The first read of a long record scans it: minutes for the largest. */
export const SESSIONS_TIMEOUT_MS = 300_000;

/** "Oct 17, 4:27 PM". */
export function shortWhen(ms: number): string {
    if (!ms) return t("historyNav.unknownTime");
    return new Date(ms).toLocaleString(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
}

/** The end of a local calendar day, `yyyy-mm-dd`, in Unix ms; null for anything else. */
export function endOfDayMs(day: string): number | null {
    const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day);
    if (!m) return null;
    const end = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]) + 1).getTime() - 1;
    return Number.isFinite(end) ? end : null;
}

/** A session as one conversation holds it: its end and its times there. */
type SessionThere = Pick<HistorySession, "session_id"> & HistorySessionPart;

/**
 * Every session with lines in the conversation `zone`, oldest first. A session
 * that carried on after the archive is in each conversation it has lines in.
 */
function sessionsIn(zone: string, sessions: HistorySession[]): SessionThere[] {
    return sessions
        .flatMap((s) => s.conversations.filter((c) => c.zone === zone).map((c) => ({ ...c, session_id: s.session_id })))
        .sort((a, b) => a.first_ms - b.first_ms);
}

/** A session in the "Jump to" list. */
export function sessionLabel(s: Pick<HistorySession, "session_id" | "first_ms" | "last_ms">): string {
    const id = t("historyNav.session", { id: s.session_id.slice(0, 8) });
    // Sessions older than the receive-time sidecar have no times.
    if (!s.first_ms && !s.last_ms) return `${id} · ${t("historyNav.noTime")}`;
    return `${id} · ${shortWhen(s.first_ms)} – ${shortWhen(s.last_ms)}`;
}

/** The line of a position in the conversation shown: an archive's, or the current one's. */
async function lineAt(blockId: string, archive: string | null, at: { at_ms?: number; at_byte?: number }): Promise<number> {
    const loc = await RpcApi.HistoryLocateCommand(TabRpcClient, { block_id: blockId, ...(archive ? { archive_zone: archive } : {}), ...at });
    return loc.line;
}

export function HistoryNavigator(props: HistoryNavigatorProps): JSX.Element {
    const [archives, setArchives] = createSignal<AgentArchiveRow[]>([]);
    const [sessions, setSessions] = createSignal<HistorySession[] | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [jumping, setJumping] = createSignal(false);
    const [day, setDay] = createSignal("");
    // The jump list goes back to its prompt after each jump, so the same
    // session can be picked again.
    const [picked, setPicked] = createSignal("");
    const [counting, setCounting] = createSignal(false);

    createEffect(
        on(
            () => props.agentId,
            async (id) => {
                if (!id) return;
                // Separately: the archive list is quick, while the first read of
                // a long record scans it (a 1 GB one takes well over the default
                // RPC timeout); later reads only what was appended.
                RpcApi.AgentSessionListArchivesCommand(TabRpcClient, { definition_id: id, limit: 100 })
                    .then((rows) => setArchives(rows ?? []))
                    .catch((e) => setError(String(e)));
                setCounting(true);
                try {
                    const record = await RpcApi.HistoryAgentSessionsCommand(TabRpcClient, { definition_id: id }, { timeout: SESSIONS_TIMEOUT_MS });
                    setSessions(record?.sessions ?? []);
                } catch (e) {
                    setError(String(e));
                } finally {
                    setCounting(false);
                }
            }
        )
    );

    /** The zone the reader shows: the archive, or the agent's current conversation. */
    const zone = (): string => props.archiveZone() ?? `agent:${props.agentId}:current`;
    /** Its sessions, oldest first. */
    const shown = createMemo(() => sessionsIn(zone(), sessions() ?? []));

    const locate = async (at: { at_ms?: number; at_byte?: number }) => {
        const newest = props.onPick();
        setJumping(true);
        try {
            const line = await lineAt(props.readBlockId, props.archiveZone(), at);
            if (!newest()) return;
            setError(null);
            props.onJump(line);
        } catch (e) {
            if (newest()) setError(String(e));
        } finally {
            setJumping(false);
            setPicked("");
        }
    };

    const conversationOptions = createMemo(() => [
        { value: CURRENT, label: t("historyNav.current") },
        ...archives().map((a) => ({
            value: a.archive_zoneid,
            label: `${t("historyNav.archived", { when: shortWhen(a.archived_at_ms) })}${a.preview ? ` · ${a.preview.slice(0, 60)}` : ""}`,
        })),
    ]);
    const jumpOptions = createMemo(() => [
        { value: "", label: shown().length ? t("historyNav.jumpPrompt") : t("historyNav.noSessions") },
        ...shown().map((s) => ({ value: String(s.end_byte), label: sessionLabel(s) })),
    ]);

    return (
        <div class="agent-history-nav">
            <Show when={archives().length > 0}>
                <Select
                    options={conversationOptions()}
                    value={props.archiveZone() ?? CURRENT}
                    onChange={(v) => props.onOpenArchive(v === CURRENT ? null : v)}
                    density="compact"
                    ariaLabel={t("historyNav.conversation")}
                />
            </Show>
            <Show when={counting()}>
                <span class="agent-history-nav-count">{t("historyNav.counting")}</span>
            </Show>
            <Show when={sessions() !== null}>
                <span class="agent-history-nav-count">
                    {t("historyNav.sessions", { count: shown().length })}
                </span>
                <Select
                    options={jumpOptions()}
                    value={picked()}
                    onChange={(v) => {
                        setPicked(v);
                        if (v) void locate({ at_byte: Number(v) });
                    }}
                    density="compact"
                    disabled={jumping() || shown().length === 0}
                    ariaLabel={t("historyNav.jumpLabel")}
                />
            </Show>
            <TextInput
                type="date"
                density="compact"
                value={day()}
                aria-label={t("historyNav.jumpDate")}
                disabled={jumping()}
                onChange={(e) => {
                    const value = e.currentTarget.value;
                    setDay(value);
                    const end = endOfDayMs(value);
                    if (end !== null) void locate({ at_ms: end });
                }}
            />
            <Show when={props.hasOlder?.() && props.onShowOlder}>
                <Button tone="quiet" density="compact" icon="arrow-up" onClick={() => props.onShowOlder?.()}>
                    {t("historyNav.showOlder")}
                </Button>
            </Show>
            <Show when={props.mode() !== "live" && props.hasNewer()}>
                <Button tone="quiet" density="compact" onClick={() => props.onShowNewer()}>
                    {t("historyNav.showNewer")}
                </Button>
            </Show>
            <Show when={props.mode() !== "live"}>
                <Button tone="quiet" density="compact" icon="arrow-down" onClick={() => props.onLatest()}>
                    {props.mode() === "archive" ? t("historyNav.backCurrent") : t("historyNav.backLatest")}
                </Button>
            </Show>
            <Show when={error()}>
                <span class="agent-history-nav-error">⚠ {error()}</span>
            </Show>
        </div>
    );
}
