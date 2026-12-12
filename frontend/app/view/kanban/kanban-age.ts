// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the age at the foot of a Kanban card ("8d") says when the pointer rests on it: how long ago the card
// last moved in words, and when.

import { t as tr } from "@/app/i18n/i18n";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const WEEK = 7 * DAY;

/** The age in words, in the one unit its short label uses ("8 days", "1 hour"). */
export function ageInWords(ms: number): string {
    const unit = (key: string, size: number) => tr(`kanbanBoard.card.age.${key}`, { count: Math.floor(ms / size) });
    if (ms < MINUTE) return unit("second", 1000);
    if (ms < HOUR) return unit("minute", MINUTE);
    if (ms < 48 * HOUR) return unit("hour", HOUR);
    if (ms < 14 * DAY) return unit("day", DAY);
    return unit("week", WEEK);
}

/** When the card last moved, as the person's locale writes a date and time; the year only when it is not this one. */
export function movedAtText(at: number, now: number): string {
    const sameYear = new Date(at).getFullYear() === new Date(now).getFullYear();
    return new Date(at).toLocaleString(undefined, {
        year: sameYear ? undefined : "numeric",
        month: "short",
        day: "numeric",
        hour: "numeric",
        minute: "2-digit",
    });
}

/** The tooltip on a card's age: "Last moved 8 days ago, Dec 4, 3:12 PM". */
export function cardAgeTip(updatedAt: number, now: number): string {
    return tr("kanbanBoard.card.sinceMovedAt", {
        age: ageInWords(Math.max(0, now - updatedAt)),
        when: movedAtText(updatedAt, now),
    });
}
