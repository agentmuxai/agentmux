// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The tmux sessions of this computer for the command palette (`tmux:control`): one "Attach tmux session"
 * row for each session AgentMux is not mirroring, and one "Detach" row for each it is. The list is read
 * from tmux when the palette lists commands and is at least a few seconds old, so a session started in a
 * terminal a moment ago is there the next time it opens.
 */

import type { CommandEntry } from "@/app/store/command-registry";
import { settingsAtom } from "@/app/store/config-signals";
import { atoms } from "@/app/store/global";
import { pushNotification } from "@/app/store/flash-notifications";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { TmuxSessionInfo } from "@/types/rpc/TmuxSessionInfo";
import { createSignal } from "solid-js";

/** The connection the palette lists: this computer's tmux. */
const CONNECTION = "local";
/** How old a list may be before the palette asks tmux again. */
const STALE_MS = 3000;

const [sessions, setSessions] = createSignal<TmuxSessionInfo[]>([]);
let fetchedAt = 0;
let inFlight = false;

/** Whether the mirror is turned on in the settings. */
export const tmuxControlEnabled = (): boolean => settingsAtom()?.["tmux:control"] === true;

/** Asks tmux for the sessions, unless that was done a moment ago. Never throws: no tmux is an empty list. */
export async function refreshTmuxSessions(force = false): Promise<void> {
    if (inFlight || (!force && Date.now() - fetchedAt < STALE_MS)) return;
    inFlight = true;
    try {
        const result = await RpcApi.TmuxSessionsCommand(TabRpcClient, { connection: CONNECTION });
        setSessions(result.sessions);
    } catch {
        setSessions([]);
    } finally {
        fetchedAt = Date.now();
        inFlight = false;
    }
}

function fail(title: string, message: string): void {
    pushNotification({
        icon: "fa-triangle-exclamation",
        title,
        message,
        timestamp: new Date().toISOString(),
        type: "error",
        expiration: Date.now() + 8000,
    });
}

/** Mirrors `session`: its windows become tabs of the workspace in view. */
export async function attachTmuxSession(session: string): Promise<void> {
    try {
        await RpcApi.TmuxAttachCommand(TabRpcClient, {
            connection: CONNECTION,
            session,
            workspaceId: atoms.workspace()?.oid ?? "",
        });
    } catch (error) {
        fail(t("tmux.attach.failed", { name: session }), String(error));
    }
    void refreshTmuxSessions(true);
}

/** Stops mirroring `session`: its tabs go and tmux keeps it running. */
export async function detachTmuxSession(session: string): Promise<void> {
    try {
        await RpcApi.TmuxDetachCommand(TabRpcClient, { connection: CONNECTION, session, workspaceId: "" });
    } catch (error) {
        fail(t("tmux.detach.failed", { name: session }), String(error));
    }
    void refreshTmuxSessions(true);
}

/** The palette's tmux rows. Empty with the setting off, and nothing is asked of tmux then. */
export function tmuxSessionEntries(): CommandEntry[] {
    if (!tmuxControlEnabled()) return [];
    void refreshTmuxSessions();
    return sessions().map((session) => {
        const mirrored = session.attached;
        return {
            id: `tmux:${mirrored ? "detach" : "attach"}:${session.name}`,
            label: t(mirrored ? "tmux.detach.label" : "tmux.attach.label", { name: session.name }),
            category: "tmux",
            icon: "table-columns",
            keywords: "tmux session mirror windows tabs",
            detail: session.windows === 1 ? t("tmux.windows.one") : t("tmux.windows.many", { count: session.windows }),
            execute: () => (mirrored ? detachTmuxSession(session.name) : attachTmuxSession(session.name)),
        };
    });
}
