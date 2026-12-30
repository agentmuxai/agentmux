// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the status bar's waiting LED says: who waits on the person, oldest first, and where a click goes. It reads the
 * same registry as the waiting tone (`waiting-for-you.ts`: a pane's `waiting-for-input` and `waiting-ended` events are its
 * first and last wait), so the LED blinks exactly while a tone is owed, whether or not the tone is muted or the window
 * is in front. Pure functions over that registry's lists, so each rule is a test.
 */

import { t } from "@/app/i18n/i18n";
import type { AttentionItem } from "@/app/notification/attention-list";
import type { WaitingApp, WaitingElsewhere, WaitingPane } from "@/app/notification/waiting-for-you";
import type { SummaryClick } from "./summary";

interface LedWait {
    /** Unique among the waits. */
    key: string;
    /** Who asks: the agent's or pane's name, or "AgentMux" for a request with no pane. */
    name: string;
    /** What it wants, in a few words, led by a verb. */
    what: string;
    /** When it began to wait (unix ms). */
    since: number;
    /** Where a click on the LED goes for it. */
    click: SummaryClick;
}

/** The name a request with no pane is shown under. */
const APP_NAME = "AgentMux";

type Who = (blockId: string) => { name: string; color?: string; agentId?: string };

/**
 * The panes that wait but are not in this window's registry: the ones srv's runtime rows report (an agent in another window or a
 * floating pane, an agent of another machine), then the ones srv announced for another window. A tone is heard from whichever
 * window plays it, so each window's LED lists them all; a click reveals the pane where it is.
 */
export function otherWindowWaits(local: WaitingPane[], items: AttentionItem[], elsewhere: WaitingElsewhere[], who: Who): AttentionItem[] {
    const have = new Set(local.map((p) => p.blockId));
    const out: AttentionItem[] = [];
    for (const item of items) {
        if (have.has(item.blockId)) continue;
        have.add(item.blockId);
        out.push(item);
    }
    for (const e of elsewhere) {
        if (have.has(e.blockId)) continue;
        have.add(e.blockId);
        const { name, color, agentId } = who(e.blockId);
        out.push({ blockId: e.blockId, name, color, ...(agentId ? { agentId } : {}), what: e.what, since: e.since, kinds: [e.kind], local: false });
    }
    return out;
}

/** The panes and the requests of no pane that wait, as one list, the one waiting longest first. */
export function ledWaits(panes: WaitingPane[], apps: WaitingApp[], who: Who, others: AttentionItem[] = []): LedWait[] {
    const waits: LedWait[] = [
        ...panes.map((p): LedWait => {
            const { name, color, agentId } = who(p.blockId);
            return {
                key: `pane:${p.blockId}`,
                name,
                what: p.what,
                since: p.since,
                click: { to: "pane", item: { blockId: p.blockId, name, color, ...(agentId ? { agentId } : {}), what: p.what, since: p.since, kinds: p.kinds, local: true } },
            };
        }),
        ...others.map(
            (item): LedWait => ({ key: `pane:${item.blockId}`, name: item.name, what: item.what, since: item.since, click: { to: "pane", item } })
        ),
        ...apps.map(
            (a): LedWait => ({ key: `app:${a.key}`, name: APP_NAME, what: a.what, since: a.since, click: { to: "app", kind: a.kind, key: a.key } })
        ),
    ];
    return waits.sort((a, b) => a.since - b.since);
}

/** The most lines the tip lists before it says how many more. */
const TIP_LINES = 6;

/** The hover: how many wait as the title, then who and for what, one line each, then how the click works. The body's
 *  single line breaks show as breaks in the status bar's balloon (StatusBarTip.scss). */
export function ledTip(waits: LedWait[]): string {
    const lines = waits.slice(0, TIP_LINES).map((w) => `${w.name} ${w.what}`);
    if (waits.length > TIP_LINES) lines.push(t("statusBar.waitingLed.more", { count: waits.length - TIP_LINES }));
    const body = [...lines, t("statusBar.waitingLed.go")].join("\n");
    return `${t("statusBar.waitingLed.title", { count: waits.length })}\n\n${body}`;
}

/** Which wait the next click goes to: the oldest first, then each one after it in turn, and the oldest again after the last.
 *  `after` is the key of the one the last click went to; one that has since been answered starts the round again. */
export function nextWait(waits: LedWait[], after: string | undefined): LedWait | undefined {
    if (waits.length === 0) return undefined;
    const at = waits.findIndex((w) => w.key === after);
    return waits[at < 0 ? 0 : (at + 1) % waits.length];
}
