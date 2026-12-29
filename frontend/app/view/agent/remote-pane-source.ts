// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Where a remote pane's transcript comes from. A local pane reads its block's output file; a remote pane reads what
 * this computer's srv holds of the other computer's agent (`remotepane.*`, crates/srv-core/src/backend/remote_panes;
 * docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md, phase 2), through the same
 * history load and transcript cursor:
 *
 * - `open`: the newest lines held, the pane's first screen. A feed still connecting holds none yet, so `open` waits
 *   for its first snapshot (or its end, or FIRST_SNAPSHOT_WAIT_MS) and the pane opens on what the host shows.
 * - `older`: the page above the lines the pane shows, read back from the host when srv no longer holds it.
 * - `subject`: each change of the feed as a transcript event with its position, which the cursor places by line.
 * - `readRange`: the cursor's gap reads.
 *
 * Its stream is `r:<computer>:<agent>`, so no position of it is ever taken for a local stream's.
 */

import { createSignal, type Accessor } from "solid-js";
import { onMuxEvent } from "@/app/store/mps";
import { setBlockMeta } from "@/app/store/block-meta";
import { getBlockMetaKeyAtom } from "@/app/store/block-atom-cache";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { RemoteTarget } from "@/app/store/remote-pane-guard";
import type { RemotePaneConnection } from "@/types/rpc/RemotePaneConnection";
import type { RemoteComputersResult } from "@/types/rpc/RemoteComputersResult";
import type { RemotePaneChange } from "@/types/rpc/RemotePaneChange";
import type { RemotePaneLines } from "@/types/rpc/RemotePaneLines";
import type { RemotePaneOpenResult } from "@/types/rpc/RemotePaneOpenResult";
import { stringToBase64 } from "@/util/util";
import { remoteProviderMeta } from "./open-remote-pane";
import { createRemoteDrive, type RemoteDrive, type RemoteDriveRpc } from "./remote-pane-drive";
import type { CursorReadResult, TranscriptFileEvent } from "./transcript-cursor";

/** Longest `open` waits for a connecting feed's first snapshot before the pane opens on what it has. */
export const FIRST_SNAPSHOT_WAIT_MS = 10_000;
/** Lines a fresh snapshot is read back from, at most: the newest, as many as the pane opens with. */
const SNAPSHOT_TAIL_LINES = 2_000;

/** What the pane reads through, so a test can stand in for srv. */
export interface RemotePaneRpc extends RemoteDriveRpc {
    open(blockId: string, target: RemoteTarget): Promise<RemotePaneOpenResult>;
    range(target: RemoteTarget, offset: number, limit: number): Promise<RemotePaneLines>;
    older(target: RemoteTarget): Promise<RemotePaneLines>;
    close(blockId: string): Promise<void>;
    computers(): Promise<RemoteComputersResult>;
    /** The other computer's name as this pane last knew it, kept with its block: empty when it never did. */
    rememberedName(blockId: string): string;
    rememberName(blockId: string, name: string): Promise<void>;
    /** The pane's block has no provider yet (it was opened without one): give it the one the feed named, and its format. */
    adoptProvider(blockId: string, provider: string): Promise<void>;
    onChange(target: RemoteTarget, fn: (change: RemotePaneChange) => void): () => void;
}

/** The event a remote pane's changes come under. */
export function remotePaneEvent(target: RemoteTarget): `remotepane:${string}` {
    return `remotepane:${target.computer}:${target.agent}`;
}

const srvRpc: RemotePaneRpc = {
    open: (blockId, t) => RpcApi.RemotePaneOpenCommand(TabRpcClient, { block_id: blockId, computer: t.computer, agent: t.agent }, { timeout: 15_000 }),
    range: (t, offset, limit) => RpcApi.RemotePaneRangeCommand(TabRpcClient, { computer: t.computer, agent: t.agent, offset, limit }, { timeout: 15_000 }),
    // Reads a page from the other computer: as slow as the network.
    older: (t) => RpcApi.RemotePaneOlderCommand(TabRpcClient, { computer: t.computer, agent: t.agent }, { timeout: 30_000 }),
    close: (blockId) => RpcApi.RemotePaneCloseCommand(TabRpcClient, { block_id: blockId }),
    computers: () => RpcApi.RemotePaneComputersCommand(TabRpcClient),
    rememberedName: (blockId) => getBlockMetaKeyAtom(blockId, "remote:computer_name")() ?? "",
    rememberName: async (blockId, name) => {
        await setBlockMeta(blockId, { "remote:computer_name": name });
    },
    adoptProvider: async (blockId, provider) => {
        if (getBlockMetaKeyAtom(blockId, "agentProvider")()) return;
        await setBlockMeta(blockId, remoteProviderMeta(provider));
    },
    // The host answers a send at once (it takes it or refuses it), so no long wait.
    send: (t, message, messageId) =>
        RpcApi.RemotePaneSendCommand(TabRpcClient, { computer: t.computer, agent: t.agent, message, message_id: messageId }, { timeout: 20_000 }),
    onChange: (t, fn) => onMuxEvent(remotePaneEvent(t), fn),
};

/** A page of the host's transcript: `lines` start at line `from_line` of generation `gen`. */
export interface RemotePage {
    gen: string;
    from_line: number;
    lines: string[];
}

export interface RemotePaneSource {
    readonly target: RemoteTarget;
    /** The stream its positions are in: `r:<computer>:<agent>`. */
    readonly stream: string;
    /** The pane's first screen: the newest lines held. Asked once; later calls get the same answer. */
    open(): Promise<RemotePage>;
    /** Up to `max` lines just above line `before`, or null when there are none (the start, or another generation). */
    older(before: number, max: number): Promise<RemotePage | null>;
    readRange(offset: number, limit: number, expectGen: string): Promise<CursorReadResult>;
    /** The feed's lines as transcript events, in order. */
    readonly subject: { subscribe(fn: (event: TranscriptFileEvent) => void): { unsubscribe(): void } };
    /** How the feed stands now (connecting until `open` answers), for the pane's banner. */
    readonly connection: Accessor<RemotePaneConnection>;
    /** The other computer's name as it was paired, never its id: also after this computer stopped keeping it. */
    readonly hostname: Accessor<string>;
    /** Watching or driving: the person's own click turns driving on (remote-pane-drive.ts). */
    readonly drive: RemoteDrive;
    /** Calls `fn` when the pane's copy of the transcript starts over, with the line its new one starts at. */
    onStartOver(fn: (from: number) => void): () => void;
    /** The pane has started over: the stream applied the feed's reset to what it shows. */
    startedOver(from: number): void;
    /** The pane closed: its feed is let go. */
    dispose(): void;
}

function pageOf(res: RemotePaneLines): RemotePage {
    return { gen: res.gen, from_line: res.from_line, lines: res.lines };
}

/** The cursor's gap read: lines srv holds at `offset`, or a mismatch when they are gone or of another generation. */
async function readHostRange(rpc: RemotePaneRpc, target: RemoteTarget, stream: string, offset: number, limit: number, expectGen: string): Promise<CursorReadResult> {
    const res = await rpc.range(target, offset, limit);
    // A line srv no longer holds can't be read here: the cursor skips it, as it does a generation gone.
    const missing = res.gen !== expectGen || (res.lines.length > 0 && res.from_line !== offset);
    return { lines: missing ? [] : res.lines, stream, gen: res.gen, genMismatch: missing };
}

/** Up to `max` lines just above line `before` of the history of generation `gen`: what srv holds, else a page read back from the host. */
async function readOlderPage(rpc: RemotePaneRpc, target: RemoteTarget, gen: string, before: number, max: number): Promise<RemotePage | null> {
    if (before <= 0 || !gen) return null;
    const above = async (): Promise<RemotePage | null> => {
        const start = Math.max(0, before - max);
        const res = await rpc.range(target, start, before - start);
        if (res.gen !== gen || res.from_line >= before) return null;
        return { gen: res.gen, from_line: res.from_line, lines: res.lines.slice(0, before - res.from_line) };
    };
    const held = await above();
    if (held) return held;
    // srv no longer holds them (or never did): it reads the page before its oldest line from the host.
    const back = await rpc.older(target);
    if (back.gen !== gen || back.held_from >= before) return null;
    return above();
}

/** What the pane's banner shows: how the feed stands and the other computer's name. */
function createBannerState(blockId: string, target: RemoteTarget, rpc: RemotePaneRpc) {
    const [connection, setConnection] = createSignal<RemotePaneConnection>({ state: "connecting" });
    const remembered = rpc.rememberedName(blockId);
    const [hostname, setHostname] = createSignal(remembered || t("remoteBanner.unknownHost"));
    // A change heard while `open` was answered is newer than its answer.
    let heard = false;
    void rpc
        .computers()
        .then((res) => {
            const found = res.computers.find((c) => c.id === target.computer);
            if (!found?.hostname) return;
            setHostname(found.hostname);
            if (found.hostname !== remembered) return rpc.rememberName(blockId, found.hostname);
        })
        .catch(() => {});
    return {
        connection,
        hostname,
        hear(change: RemotePaneChange) {
            if (change.kind !== "connection" || !change.connection) return;
            heard = true;
            setConnection(change.connection);
        },
        opened(answer: RemotePaneConnection) {
            if (!heard) setConnection(answer);
        },
        /** srv could not open the feed (this computer is no longer paired, or srv is not answering): it says why, here. */
        failed(err: unknown) {
            // A change heard while `open` was pending is the feed's own word, newer than a refused or timed-out answer.
            if (heard) return;
            setConnection({ state: "ended", reason: "unavailable", message: err instanceof Error ? err.message : String(err) });
        },
    };
}

/** Who is told that the pane's copy of the transcript started over, and at which line. */
function createStartOvers() {
    const listeners = new Set<(from: number) => void>();
    return {
        on: (fn: (from: number) => void) => (listeners.add(fn), () => void listeners.delete(fn)),
        tell: (from: number) => listeners.forEach((fn) => fn(from)),
        clear: () => listeners.clear(),
    };
}

/** The pane `blockId`'s source for the remote agent `target`. */
export function createRemotePaneSource(blockId: string, target: RemoteTarget, rpc: RemotePaneRpc = srvRpc): RemotePaneSource {
    const stream = `r:${target.computer}:${target.agent}`;
    const listeners = new Set<(change: RemotePaneChange) => void>();
    const banner = createBannerState(blockId, target, rpc);
    const drive = createRemoteDrive(target, rpc);
    const startOvers = createStartOvers();
    // Changes are heard from the start, so a snapshot that lands while `open` is answered is not missed.
    const stopChanges = rpc.onChange(target, (change) => {
        banner.hear(change);
        // The host's hello answers after the open does, and again at each reconnect.
        if (change.kind === "send" && change.send !== undefined) drive.learn(change.send);
        for (const listener of [...listeners]) listener(change);
    });
    let firstScreen: Promise<RemotePage> | null = null;
    /** The generation the pane's history is of: older pages of another are not this conversation's. */
    let historyGen = "";
    let disposed = false;

    const tail = (from: number, next: number) => {
        const start = Math.max(from, next - SNAPSHOT_TAIL_LINES);
        return rpc.range(target, start, next - start);
    };

    /** The first snapshot of a feed still connecting, or null when it ended or took too long. */
    function nextSnapshot(): Promise<RemotePaneChange | null> {
        return new Promise((resolve) => {
            const finish = (change: RemotePaneChange | null) => {
                clearTimeout(timer);
                listeners.delete(hear);
                resolve(change);
            };
            const hear = (change: RemotePaneChange) => {
                if (change.kind === "snapshot") finish(change);
                else if (change.kind === "connection" && change.connection?.state === "ended") finish(null);
            };
            const timer = setTimeout(() => finish(null), FIRST_SNAPSHOT_WAIT_MS);
            listeners.add(hear);
        });
    }

    async function openFirstScreen(): Promise<RemotePage> {
        const snapshot = nextSnapshot();
        const opened = await rpc.open(blockId, target).catch((err) => {
            if (!disposed) banner.failed(err);
            throw err;
        });
        if (!disposed) {
            banner.opened(opened.connection);
            drive.learnFromOpen(opened.send);
            // A pane opened without a provider reads the feed's, before its first screen is parsed.
            if (opened.provider) await rpc.adoptProvider(blockId, opened.provider).catch(() => {});
        }
        let page = pageOf(opened.lines);
        if (!page.gen && opened.connection.state !== "ended") {
            const first = await snapshot;
            if (first && !disposed) page = pageOf(await tail(first.from_line ?? 0, first.next_line ?? 0));
        }
        historyGen ||= page.gen;
        return page;
    }

    const older = (before: number, max: number) => readOlderPage(rpc, target, historyGen, before, max);

    const subject: RemotePaneSource["subject"] = {
        subscribe(fn) {
            const history: FollowedHistory = { openedGen: () => historyGen, adoptGen: (gen) => (historyGen = gen), startedOver: startOvers.tell };
            const follow = createFollower(stream, target, rpc, fn, tail, history);
            listeners.add(follow.hear);
            return {
                unsubscribe() {
                    listeners.delete(follow.hear);
                    follow.stop();
                },
            };
        },
    };

    return {
        target,
        stream,
        open: () => (firstScreen ??= openFirstScreen()),
        older,
        readRange: (offset, limit, expectGen) => readHostRange(rpc, target, stream, offset, limit, expectGen),
        subject,
        connection: banner.connection,
        hostname: banner.hostname,
        drive,
        onStartOver: startOvers.on,
        startedOver: startOvers.tell,
        dispose() {
            if (disposed) return;
            disposed = true;
            stopChanges();
            listeners.clear();
            startOvers.clear();
            void rpc.close(blockId).catch(() => {});
        },
    };
}

/** What following the feed tells the pane's history, and asks of it. */
interface FollowedHistory {
    /** The generation the pane's opening history was read from: the one it shows until the feed says another. */
    openedGen(): string;
    /** The feed's lines are of another generation now: older pages are read from that one. */
    adoptGen(gen: string): void;
    /** A pane that opened before its feed had lines got its first ones, starting at line `from`. */
    startedOver(from: number): void;
}

/**
 * Turns the feed's changes into transcript events, one read at a time so they stay in order. An append is read
 * from srv at its line; a snapshot (the feed connected again) is read from its newest lines, and the cursor drops
 * what the pane already shows. A snapshot of another generation is another transcript: the pane starts over.
 */
function createFollower(
    stream: string,
    target: RemoteTarget,
    rpc: RemotePaneRpc,
    emit: (event: TranscriptFileEvent) => void,
    tail: (from: number, next: number) => Promise<RemotePaneLines>,
    history: FollowedHistory,
) {
    let chain: Promise<void> = Promise.resolve();
    let stopped = false;
    let gen = "";

    const place = (res: RemotePaneLines, fresh: boolean) => {
        if (stopped) return;
        const shown = gen || history.openedGen();
        // Another transcript than the one shown starts the pane over, at these lines. So do the first lines of a feed the
        // pane opened without, which has nothing to clear.
        if (fresh && res.gen && res.gen !== shown) {
            if (shown) emit({ fileop: "truncate", startsAt: res.from_line });
            else history.startedOver(res.from_line);
        }
        if (res.gen) {
            gen = res.gen;
            history.adoptGen(res.gen);
        }
        if (res.lines.length === 0) return;
        const end = res.from_line + res.lines.length;
        emit({
            fileop: "append",
            data64: stringToBase64(res.lines.join("\n") + "\n"),
            pos: [{ stream, gen: res.gen, line: res.from_line, lines: end }],
        });
    };
    const then = (read: () => Promise<void>) => {
        chain = chain.then(read).catch((err) => console.warn(`[remote-pane] ${stream}: ${err?.message ?? String(err)}`));
    };

    return {
        hear(change: RemotePaneChange) {
            if (stopped) return;
            if (change.kind === "append" && change.line !== undefined && change.count) {
                const { line, count } = change;
                then(async () => place(await rpc.range(target, line, count), false));
            } else if (change.kind === "snapshot") {
                const { from_line = 0, next_line = 0 } = change;
                then(async () => place(await tail(from_line, next_line), true));
            }
        },
        stop() {
            stopped = true;
        },
    };
}
