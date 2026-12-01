// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// "Being viewed by" on an agent's pane: only for this pane's agent, "driving" beside a device that sent it a message
// in the last two minutes, and first, for each driver, the native or container sentence of what that lets it do.

import { cleanup, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const [data, setData] = createSignal<any>(null);

vi.mock("@/app/store/domain-store", () => ({
    createDomainStore: () => ({ data: () => data(), follow: () => {} }),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { BeingViewedStrip } from "./BeingViewedStrip";

const NOW = 1_800_000_000_000;
const row = (device_id: string, device_name: string, block_id: string, last_sent_ms?: number) => ({
    device_id,
    device_name,
    device_kind: device_id.startsWith("c") ? "computer" : "phone",
    agent: `agent-${block_id}`,
    block_id,
    since_ms: NOW - 60_000,
    ...(last_sent_ms === undefined ? {} : { last_sent_ms }),
});
const watching = (rows: any[]) => setData({ watching: rows, now_ms: NOW, local_ms: Date.now() });

beforeEach(() => setData(null));
afterEach(cleanup);

describe("BeingViewedStrip", () => {
    it("shows nothing while nobody watches this pane's agent, even when another agent is watched", () => {
        watching([row("c1", "Studio Mac", "other-block")]);
        render(() => <BeingViewedStrip blockId="b1" isContainer={() => false} />);
        expect(screen.queryByRole("status")).toBeNull();
    });

    it("names each device watching this agent, with no driving line while none sends", () => {
        watching([row("c1", "Studio Mac", "b1"), row("p1", "Pixel 9", "b1"), row("c2", "Laptop", "other-block")]);
        render(() => <BeingViewedStrip blockId="b1" isContainer={() => false} />);
        const strip = screen.getByRole("status");
        // Both have watched as long: by name.
        expect(strip.textContent).toBe("Being viewed byPixel 9Studio Mac");
        expect(strip.classList.contains("agent-being-viewed--driving")).toBe(false);
        expect(strip.getAttribute("data-zoom-scope")).toBe("chrome");
    });

    it("says what driving lets a device do first, the native sentence for a native agent", () => {
        watching([row("c1", "Studio Mac", "b1", NOW - 1000), row("p1", "Pixel 9", "b1")]);
        render(() => <BeingViewedStrip blockId="b1" isContainer={() => false} />);
        const strip = screen.getByRole("status");
        expect(strip.classList.contains("agent-being-viewed--driving")).toBe(true);
        expect(strip.querySelector(".agent-being-viewed-drive")?.textContent).toBe(
            "Studio Mac can send messages to this agent, and a native agent runs commands on this computer: that computer can cause commands to run here, as this agent."
        );
        expect(strip.querySelector(".agent-being-viewed-driving")?.closest(".agent-being-viewed-who")?.textContent).toBe("Studio Macdriving");
    });

    it("and the container sentence for a container agent", () => {
        watching([row("c1", "Studio Mac", "b1", NOW - 1000)]);
        render(() => <BeingViewedStrip blockId="b1" isContainer={() => true} />);
        expect(screen.getByRole("status").querySelector(".agent-being-viewed-drive")?.textContent).toBe(
            "Studio Mac can send messages to this agent. The agent can reach what its container can reach: its mounts and its network access."
        );
    });
});
