// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Run files for the harness's own tests.

import { SCHEMA_VERSION } from "./schema.mjs";

const MB = 1024 * 1024;

/** A valid run file; `over` replaces top-level fields. */
export function sampleRun(over = {}) {
    return {
        schemaVersion: SCHEMA_VERSION,
        runId: "20261207T100000Z-agentmux-cold-1",
        startedAt: "2026-12-07T10:00:00.000Z",
        harness: { commit: "7b19b09ebf", configHash: "abc123" },
        host: { id: "win-test", os: "windows", osBuild: "10.0.26100", hardware: { cpu: "test cpu", cores: 8, memoryMb: 16384 }, display: { width: 1920, height: 1080, scale: 1 } },
        product: { id: "agentmux", client: "desktop", kind: "desktop", version: "0.60.62", versionAtEnd: "0.60.62", installedAt: "2026-12-07T09:00:00.000Z" },
        profile: "monthly",
        kind: "cold",
        metric: "private_working_set",
        markers: { t1Ms: 900, t2Ms: 1200, t3Ms: 1500, t4Ms: 2600 },
        states: { S0: { samples: [300 * MB, 301 * MB, 299 * MB], processCount: 9 } },
        valid: true,
        invalidReasons: [],
        notes: [],
        ...over,
    };
}
