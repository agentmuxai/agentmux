// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The lost agents of the My Agents picker: nothing is drawn while there is nothing to show, a countdown shows its date and
 * reason with a Keep that sends `retire_keep` for that agent, and the retired list is collapsed until opened and restores with
 * `retire_restore`.
 */
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AgentRetireCommand: vi.fn() } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", async () => {
    const { isNoPayloadMuxEvent } = await vi.importActual<typeof import("@/app/store/mps-events.generated")>("@/app/store/mps-events.generated");
    const mock = { muxEventSubscribe: vi.fn(() => () => {}) };
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); else if (isNoPayloadMuxEvent(eventType)) handler(null, e); } } as any);
    return { ...mock, onMuxEvent };
});

import { RetiredAgentsSection } from "./RetiredAgentsSection";

let RpcApi: typeof import("@/app/store/rpc-api").RpcApi;
const call = () => RpcApi.AgentRetireCommand as unknown as ReturnType<typeof vi.fn>;

const row = (id: string, over: object = {}) => ({ agent_id: id, agent_name: `Agent ${id}`, reason: "idle for 20 days, with no seat", ends_at_ms: 1_800_000_000_000, retired_at_ms: null, ...over });

beforeEach(async () => {
    vi.clearAllMocks();
    ({ RpcApi } = await import("@/app/store/rpc-api"));
});
afterEach(() => cleanup());

describe("RetiredAgentsSection", () => {
    it("draws nothing while no agent is retiring or retired", async () => {
        call().mockResolvedValue({ answer: { retiring: [], retired: [] } });
        render(() => <RetiredAgentsSection />);
        await waitFor(() => expect(call()).toHaveBeenCalledWith({}, { step: "retired" }));
        expect(screen.queryByTestId("agent-retire-section")).toBeNull();
    });

    it("shows a countdown with its reason and Keep stops it for that agent, then reads the lists again", async () => {
        call().mockImplementation(async (_c: unknown, d: { step: string }) => (d.step === "retired" ? { answer: { retiring: [row("a1")], retired: [] } } : { answer: { kept: true } }));
        render(() => <RetiredAgentsSection />);
        const keep = await screen.findByTestId("agent-retire-keep-a1");
        expect(screen.getByTestId("agent-retiring-a1").textContent).toContain("idle for 20 days, with no seat");
        fireEvent.click(keep);
        await waitFor(() => expect(call()).toHaveBeenCalledWith({}, { step: "retire_keep", agent: "a1" }));
        await waitFor(() => expect(call().mock.calls.filter((c) => c[1].step === "retired").length).toBeGreaterThan(1));
    });

    it("keeps the retired list closed until opened, and Restore sends retire_restore", async () => {
        call().mockImplementation(async (_c: unknown, d: { step: string }) =>
            d.step === "retired" ? { answer: { retiring: [], retired: [row("r1", { retired_at_ms: 1_800_000_000_000 })] } } : { answer: { restored: true } },
        );
        render(() => <RetiredAgentsSection />);
        const toggle = await screen.findByTestId("agent-retired-toggle");
        expect(screen.queryByTestId("agent-retired-list")).toBeNull();
        fireEvent.click(toggle);
        fireEvent.click(await screen.findByTestId("agent-retire-restore-r1"));
        await waitFor(() => expect(call()).toHaveBeenCalledWith({}, { step: "retire_restore", agent: "r1" }));
    });

    it("says why when a step is refused and keeps the row", async () => {
        call().mockImplementation(async (_c: unknown, d: { step: string }) => {
            if (d.step === "retired") return { answer: { retiring: [row("a1")], retired: [] } };
            throw new Error("a1 has no retirement counting down");
        });
        render(() => <RetiredAgentsSection />);
        fireEvent.click(await screen.findByTestId("agent-retire-keep-a1"));
        expect((await screen.findByTestId("agent-retire-error")).textContent).toContain("no retirement counting down");
        expect(screen.getByTestId("agent-retiring-a1")).toBeTruthy();
    });
});
