// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** "In history" on two rows quickly: History opens at the second, whichever agent is looked up first. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { AuditEntry } from "@/types/rpc/AuditEntry";

const openHistory = vi.fn();
vi.mock("@/app/view/agent/open-history-tab", () => ({ openOrFocusHistoryTab: (...a: unknown[]) => openHistory(...a) }));
// Lookups answered by hand, in the order they were asked.
const lookups: (() => void)[] = [];
vi.mock("./audit-history-target", () => ({
    resolveHistoryTarget: (link: { agent_id: string }) =>
        new Promise((resolve) => lookups.push(() => resolve({ agentId: link.agent_id, agentName: link.agent_id, positioned: true }))),
}));

import { AuditRow } from "./audit-row";

const entry = (byte: number): AuditEntry => ({
    id: `e${byte}`,
    ts_ms: byte,
    kind: "turn",
    agent_id: "ann",
    summary: `turn ${byte}`,
    links: { history: { agent_id: "ann", at_ms: byte, at_byte: byte } } as AuditEntry["links"],
});
const settle = () => new Promise<void>((r) => setTimeout(r));

beforeEach(() => {
    lookups.length = 0;
    openHistory.mockReset();
    render(() => [100, 200].map((byte) => <AuditRow entry={entry(byte)} now={1000} paneBlockId="audit-1" />));
    screen.getAllByRole("button", { name: "In history" }).forEach((b) => fireEvent.click(b));
});
afterEach(() => cleanup());

it.each([
    ["first", [0, 1]],
    ["last", [1, 0]],
])("ends on the second row when the first one's agent is found %s", async (_when, order) => {
    for (const i of order) {
        lookups[i]();
        await settle();
    }
    expect(openHistory.mock.calls.map((c) => c[0].at.at_byte)).toEqual([200]);
});
