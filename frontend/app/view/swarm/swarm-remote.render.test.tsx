// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The other instances' agents as rows of the Swarm's one list, through the real
 * component: names, where each runs (machine, how it was found, platform), the
 * same selection checkbox as a local row, and no machine headers or separator.
 * docs/specs/SPEC_SWARM_REFINEMENTS_2026_10_17.md §5, building on
 * docs/specs/SPEC_SWARM_OTHER_HOSTS_AND_CHANNELS_2026_10_02.md section 3 and
 * docs/specs/SPEC_SWARM_REMOTE_AGENTS_PLATFORM_TAG_AND_SELECTION_2026_10_03.md.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: () => {} }));

import type { SwarmViewModel } from "./swarm-model";
import { remoteRows, remoteSections, type SwarmOtherInstances } from "./swarm-remote";
import { RemoteOpenName } from "./swarm-remote-open-ui";
import { RemoteAgentRows } from "./swarm-view";

afterEach(cleanup);

function modelWith() {
    const [selected, setSelected] = createSignal<Set<string>>(new Set());
    return {
        selectedBlockIdsAtom: selected,
        isSelected: (key: string) => selected().has(key),
        toggleSelected: (key: string) =>
            setSelected((prev) => {
                const next = new Set(prev);
                if (next.has(key)) next.delete(key);
                else next.add(key);
                return next;
            }),
    } as unknown as SwarmViewModel;
}

const data: SwarmOtherInstances = {
    hostname: "niche",
    channel: "stable",
    hosts: [
        {
            host_id: "host:niche",
            display_name: "niche",
            tier: "host",
            channels: [
                { channel: "dev-fix-lan", seen_at_ms: Date.now(), stale: false, os: "windows", agents: [{ name: "Loap", block_id: "b1", status: "working", line: "Fixing the login race", provider: "claude" }, { name: "Korp", block_id: "b2", status: "waiting" }] },
                { channel: "old", seen_at_ms: Date.now() - 120_000, stale: true, os: "windows", agents: [{ name: "Opaz", block_id: "b3", status: "working", line: "Old news" }] },
            ],
        },
        {
            host_id: "lan:atrium#1",
            display_name: "Atrium",
            tier: "lan",
            channels: [{ channel: "stable", seen_at_ms: Date.now(), stale: false, os: "macos", agents: [{ name: "Manoz", block_id: "", status: "stopped" }, { name: "Opaz", block_id: "" }] }],
        },
        {
            host_id: "lan:legacy#2",
            display_name: "legacy",
            tier: "lan",
            channels: [{ channel: "stable", seen_at_ms: Date.now(), stale: false, agents: [{ name: "Zed", block_id: "" }] }],
        },
    ],
};

function setup(d: SwarmOtherInstances | null = data, model = modelWith()) {
    const rows = remoteRows(remoteSections(d));
    const r = render(() => <RemoteAgentRows model={model} rows={rows} />);
    return { ...r, model };
}

const rows = (container: HTMLElement) => [...container.querySelectorAll(".swarm-remote-agent-group")];
const text = (el: Element, sel: string) => el.querySelector(sel)?.textContent ?? null;
const box = (row: Element) => row.querySelector<HTMLInputElement>("input.swarm-agent-select-checkbox")!;

const rows0 = () => remoteRows(remoteSections(data))[0];

describe("RemoteAgentRows", () => {
    it("lists every remote agent as a row: this machine's channels, then the LAN, by machine, by name", () => {
        const { container } = setup();
        expect(rows(container).map((r) => [text(r, ".swarm-remote-agent-name"), text(r, ".swarm-remote-title")])).toEqual([
            ["Korp", "niche · dev-fix-lan"],
            ["Loap", "niche · dev-fix-lan"],
            ["Opaz", "niche · old"],
            ["Manoz", "Atrium"],
            ["Opaz", "Atrium"],
            ["Zed", "legacy"],
        ]);
    });

    it("has no machine headers, collapse buttons or separator of its own", () => {
        const { container } = setup();
        expect(container.querySelector(".swarm-remote")).toBeNull();
        expect(container.querySelector(".swarm-remote-section")).toBeNull();
        expect(container.querySelector(".swarm-remote-select-all")).toBeNull();
        // The only buttons are the names of agents that can be opened (swarm-remote-open-ui.tsx), never a header or a collapse.
        expect(container.querySelector("button:not(.swarm-remote-agent-open)")).toBeNull();
        // Each row is an agent group like a local agent's, so the list's own
        // spacing applies between all of them alike.
        expect(rows(container).every((r) => r.classList.contains("swarm-agent-group"))).toBe(true);
    });

    it("makes an agent of a LAN computer seen lately a button to open it, and no other", () => {
        const { container } = setup();
        const opens = [...container.querySelectorAll(".swarm-remote-agent-open")].map((b) => b.textContent);
        expect(opens).toEqual(["Manoz", "Opaz", "Zed"]);
    });

    it("opens from the keyboard as a button does: Enter and Space, once per press, and not while busy", async () => {
        const activate = vi.fn(async () => {});
        const [busy, setBusy] = createSignal(false);
        const open = { openable: () => true, busy, activate } as unknown as Parameters<typeof RemoteOpenName>[0]["open"];
        const row = rows0();
        const { getByRole } = render(() => <RemoteOpenName row={row} open={open}>Manoz</RemoteOpenName>);
        const name = getByRole("button");
        expect(name.tabIndex).toBe(0);
        fireEvent.keyDown(name, { key: "Enter" });
        await Promise.resolve();
        fireEvent.keyDown(name, { key: " " });
        await Promise.resolve();
        fireEvent.keyDown(name, { key: "Enter", repeat: true });
        fireEvent.keyDown(name, { key: "a" });
        fireEvent.click(name);
        expect(activate).toHaveBeenCalledTimes(3);
        setBusy(true);
        expect(name.getAttribute("aria-disabled")).toBe("true");
        fireEvent.keyDown(name, { key: "Enter" });
        fireEvent.click(name);
        expect(activate).toHaveBeenCalledTimes(3);
    });

    it("shows a slow open as a button does: a spinner, then a word for a screen reader, and no second open meanwhile", async () => {
        vi.useFakeTimers();
        try {
            let finish = () => {};
            const activate = vi.fn(() => new Promise<void>((done) => (finish = done)));
            const open = { openable: () => true, busy: () => false, activate } as unknown as Parameters<typeof RemoteOpenName>[0]["open"];
            const row = rows0();
            const { getByRole, queryByRole, container } = render(() => <RemoteOpenName row={row} open={open}>Manoz</RemoteOpenName>);
            const name = getByRole("button");
            fireEvent.click(name);
            expect(container.querySelector(".ui-button-spinner")).toBeNull();
            await vi.advanceTimersByTimeAsync(200);
            expect(container.querySelector(".ui-button-spinner")).not.toBeNull();
            expect(name.getAttribute("aria-busy")).toBe("true");
            fireEvent.keyDown(name, { key: "Enter" });
            expect(activate).toHaveBeenCalledTimes(1);
            await vi.advanceTimersByTimeAsync(2000);
            expect(queryByRole("status")).not.toBeNull();
            finish();
            await vi.advanceTimersByTimeAsync(0);
            expect(container.querySelector(".ui-button-spinner")).toBeNull();
            expect(name.getAttribute("aria-busy")).toBeNull();
        } finally {
            vi.useRealTimers();
        }
    });

    it("tags each row with how its machine was found and its platform", () => {
        const { container } = setup();
        expect(rows(container).map((r) => { const tags = r.querySelectorAll(".swarm-row-marks > .ui-tag"); return [tags[0]?.textContent ?? null, tags[1]?.textContent ?? null]; })).toEqual([
            ["this machine", "Windows"],
            ["this machine", "Windows"],
            ["this machine", "Windows"],
            ["LAN", "macOS"],
            ["LAN", "macOS"],
            ["LAN", null],
        ]);
    });

    it("dims a stale agent, says when it was last seen, and can't select it", () => {
        const { container } = setup();
        const stale = rows(container)[2];
        expect(stale.classList.contains("swarm-remote-agent-group--stale")).toBe(true);
        expect(text(stale, ".swarm-remote-seen")).toBe("seen 2m ago");
        expect(box(stale).disabled).toBe(true);
        expect(box(rows(container)[0]).disabled).toBe(false);
    });

    it("shows each agent's reported state as a status chip, and none when it has no state or is stale", () => {
        const { container } = setup();
        const chips = rows(container).map((r) => {
            const chip = r.querySelector(".swarm-remote-agent-status");
            // The label span only: the chip also holds the spinner glyph.
            return chip ? [chip.querySelector(".swarm-status-label")!.textContent, chip.getAttribute("data-hover-tip")] : null;
        });
        expect(chips).toEqual([
            ["question", "Waiting for an answer"], // Korp
            ["working", "Working"], // Loap
            null, // stale: whatever it last said may be long out of date
            ["stopped", "Stopped"], // Manoz
            null, // Opaz gave no state
            null, // Zed
        ]);
    });

    it("shows an agent's summary line under its row, and none when it shared none or is stale", () => {
        const { container } = setup();
        expect(rows(container).map((r) => text(r, ".swarm-remote-agent-line"))).toEqual([
            null,
            "Fixing the login race",
            null,
            null,
            null,
            null,
        ]);
    });

    // docs/specs/SPEC_SWARM_REFINEMENTS_2026_10_17.md §3: left of the name, as on a local row.
    // A provider nobody reported is a neutral mark, not the AgentMux logo
    // (REPORT_SWARM_REMOTE_PROVIDER_ICON_RCA_2026_10_18.md §6.2).
    it("shows each agent's provider icon before its name, and a neutral mark when none was reported", () => {
        const { container } = setup();
        const [korp, loap] = rows(container);
        const icon = (r: Element) => r.querySelector(".provider-logo, .swarm-provider-unknown")!;
        expect(loap.querySelector(".provider-logo")).not.toBeNull();
        expect(korp.querySelector(".provider-logo")).toBeNull();
        expect(korp.querySelector(".swarm-provider-unknown")).not.toBeNull();
        expect(korp.querySelector("img")).toBeNull();
        for (const r of [korp, loap]) {
            const name = r.querySelector(".swarm-remote-agent-name")!;
            expect(icon(r).compareDocumentPosition(name) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
        }
    });

    it("renders nothing with no other instances", () => {
        for (const d of [null, { ...data, hosts: [] }]) {
            const { container } = setup(d);
            expect(rows(container)).toHaveLength(0);
            cleanup();
        }
    });

    it("selects an agent on another machine by where it is and its name, and one on this machine by its block id", () => {
        const { container, model } = setup();
        fireEvent.click(box(rows(container)[3]));
        expect([...model.selectedBlockIdsAtom()]).toEqual(["remote:lan:atrium#1/stable/Manoz"]);
        fireEvent.click(box(rows(container)[0]));
        expect(model.isSelected("b2")).toBe(true);
    });
});
