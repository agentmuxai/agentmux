// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Keeps a remote row's object when nothing it shows changed, as swarm-node-identity.ts does for this instance's rows:
 * a refresh that brought news of one agent leaves the other rows alone. A stale row is always replaced: its last-seen
 * time is on screen ("seen 2m ago"), and that text is worked out as the row is drawn.
 */

import { remoteAgentKey } from "./swarm-fleet-targets";
import { sameValue } from "./swarm-node-identity";
import type { RemoteRow } from "./swarm-remote";

/** The row's own data: its section's other agents and last-seen time are not part of it. */
const shown = (row: RemoteRow): unknown => ({ ...row, section: { ...row.section, agents: null, seenAtMs: 0 } });

/** `next`, with each row that shows the same as before replaced by the object `previous` had, and `previous` itself when all do. */
export function stableRemoteRows(previous: RemoteRow[], next: RemoteRow[]): RemoteRow[] {
    const before = new Map(previous.map((row) => [remoteAgentKey(row.section, row.agent), row]));
    const rows = next.map((row) => {
        const old = before.get(remoteAgentKey(row.section, row.agent));
        return old && !row.section.stale && sameValue(shown(old), shown(row)) ? old : row;
    });
    return rows.length === previous.length && rows.every((row, i) => row === previous[i]) ? previous : rows;
}
