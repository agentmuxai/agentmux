// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether a quiet-hours value is a window srv can use: two 24-hour `HH:MM` times with a hyphen, as
 * crates/srv-core/src/backend/notify/router.rs parses them (`%H:%M` accepts one or two digits, spaces around
 * the hyphen and ends are trimmed). Equal start and end means "off" in srv, so a field with that value would
 * save nothing; treat it as an invalid window instead.
 */
export function isValidQuietHours(value: string): boolean {
    const match = /^(\d{1,2}):(\d{1,2})\s*-\s*(\d{1,2}):(\d{1,2})$/.exec(value.trim());
    if (!match) return false;
    const [startH, startM, endH, endM] = match.slice(1).map(Number);
    if (startH > 23 || endH > 23 || startM > 59 || endM > 59) return false;
    return startH !== endH || startM !== endM;
}
