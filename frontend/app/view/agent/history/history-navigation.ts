// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Where the History reader looks: the next page after a jump or an archive, back to the latest, an
 * archive, a jump to a line, and a position asked for from outside. Split out of AgentHistoryView.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { batch, createEffect, untrack } from "solid-js";
import { parseHistoryAt, type HistoryAt } from "./history-start-at";
import { choosePlace, HISTORY_PAGE, type HistoryReader } from "./history-reader-state";

export function useHistoryNavigation(s: HistoryReader): void {
    /** The next page after what a jump or an archive shows. */
    const loadNewer = async (): Promise<void> => {
        if (untrack(s.mode) === "live" || s.loadingOlder()) return;
        const from = s.endLine();
        const total = s.totalLines();
        if (from >= total) return;
        const seq = s.loadSeq;
        s.setLoadingOlder(true);
        try {
            const resp = await RpcApi.BlockfileReadRangeCommand(
                TabRpcClient,
                {
                    block_id: s.readBlockId,
                    filename: "output",
                    offset: from,
                    limit: Math.min(HISTORY_PAGE, total - from),
                    ...s.src(),
                },
                { timeout: 15_000 }
            );
            if (seq !== s.loadSeq || s.disposed) return;
            const lines = resp.lines ?? [];
            const stamps = s.stampsOf(resp);
            s.parser.feed(lines, stamps);
            s.accLines = s.accLines.concat(lines);
            s.accStamps = s.accStamps.concat(stamps);
            batch(() => {
                s.act.publishNow();
                s.setEndLine(from + lines.length);
            });
        } catch {
            // Non-fatal, as loadOlder: the button stays.
        } finally {
            s.setLoadingOlder(false);
        }
    };

    /** Back to following the current conversation, from its newest page. */
    const backToLatest = async (): Promise<void> => {
        const mine = choosePlace(s);
        batch(() => {
            s.setMode("live");
            s.setArchiveZone(null);
        });
        await s.act.load();
        if (mine === s.placeSeq) s.scrollToBottom?.("history-back-to-latest");
    };

    const openArchive = (zone: string | null): void => {
        if (!zone) return void backToLatest();
        choosePlace(s);
        batch(() => {
            s.setArchiveZone(zone);
            s.setMode("archive");
        });
        void s.act.loadStatic();
    };

    const pickPlace = (): (() => boolean) => {
        const mine = choosePlace(s);
        return () => mine === s.placeSeq;
    };
    const jumpTo = (line: number): void => {
        choosePlace(s);
        if (untrack(s.mode) !== "archive") s.setMode("jumped");
        void s.act.loadStatic(line);
    };
    Object.assign(s.act, { loadNewer, backToLatest, openArchive, pickPlace, jumpTo });
    useStartAt(s);
}

/** Lines loaded past the point Up asked from, so the message it lands on has something under it to scroll against. */
const LINES_PAST_LANDING = 600;

/** A position asked for from outside: the Audit's "In history", and Up from the conversation. */
function useStartAt(s: HistoryReader): void {
    let appliedAt = -1;
    // The Audit's "In history": scroll to the message. A byte locates exactly, a time to the nearest line.
    const openAt = async (at: HistoryAt): Promise<void> => {
        const archive = at.zone && !at.zone.endsWith(":current") ? at.zone : null;
        if (at.prompt === "before") return openBefore(at, archive);
        s.forgetLanding?.();
        const mine = ++s.placeSeq;
        s.setLanding(false);
        try {
            const loc = await RpcApi.HistoryLocateCommand(TabRpcClient, {
                block_id: s.readBlockId,
                ...(archive ? { archive_zone: archive } : {}),
                ...(at.at_byte !== undefined ? { at_byte: at.at_byte } : { at_ms: at.at_ms }),
            });
            if (s.disposed || mine !== s.placeSeq) return;
            batch(() => {
                s.setArchiveZone(archive);
                s.setMode(archive ? "archive" : "jumped");
            });
            void s.act.loadStatic(loc.line);
        } catch (err) {
            if (!s.disposed && mine === s.placeSeq) s.setLoadError((err as Error | undefined)?.message ?? String(err));
        } finally {
            s.props.onStartAtApplied?.();
        }
    };
    // Up from the conversation: what came before a position, landing on the person's newest message there
    // (a retry of it: unless they have `left` meanwhile).
    const openBefore = async (at: HistoryAt, archive: string | null, left?: () => boolean): Promise<void> => {
        s.landingFor = at.n;
        s.setLanding(true);
        const mine = ++s.placeSeq;
        const again = (left: () => boolean): Promise<boolean> => openBefore(at, archive, left).then(() => true);
        try {
            // The reader's own first load has started by now, so this one supersedes it.
            await Promise.resolve();
            let line = at.at_line;
            if (line === undefined && at.at_ms !== undefined && !archive) {
                line = (await RpcApi.HistoryLocateCommand(TabRpcClient, { block_id: s.readBlockId, at_ms: at.at_ms })).line;
            }
            if (s.disposed || mine !== s.placeSeq) return;
            batch(() => {
                s.setArchiveZone(archive);
                s.setMode(archive ? "archive" : "jumped");
            });
            await s.act.loadStatic(line === undefined ? undefined : line + LINES_PAST_LANDING, { stay: true });
            if (mine !== s.placeSeq) return;
            s.act.again = again;
            if (s.loadError() || !s.landOnNewest) s.setLanding(false);
            else s.landOnNewest(line, left);
        } catch (err) {
            if (s.disposed || mine !== s.placeSeq) return;
            s.act.again = again;
            batch(() => {
                s.setLoadError((err as Error | undefined)?.message ?? String(err));
                s.setLanding(false);
            });
        } finally {
            s.props.onStartAtApplied?.();
        }
    };
    createEffect(() => {
        const at = parseHistoryAt(s.props.startAt?.());
        if (!at || at.n === appliedAt) return;
        appliedAt = at.n;
        void openAt(at);
    });
}
