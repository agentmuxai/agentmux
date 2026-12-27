// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The panel under another computer's row (swarm-remote-open-ui.tsx) for one of my own computers that this one holds no
// pairing to watch: it says what stands in the way (not ticked there, blocked there, or no connection), and offers no
// link to paste.

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RemoteRow } from "./swarm-remote";
import type { RemoteOpenDeps } from "./swarm-remote-open";
import { createRemoteOpen, RemotePairPanel } from "./swarm-remote-open-ui";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/view/agent/open-remote-pane", () => ({ openRemotePane: vi.fn() }));

afterEach(cleanup);

/** The panel after a click on a row of my own computer whose ask came out as `outcome`. */
async function clicked(outcome: string, port = 0) {
    const row = { section: { host: "study-pc", tier: "lan", stale: false, myComputer: "i-study" }, agent: { name: "Ada" } } as unknown as RemoteRow;
    const deps: RemoteOpenDeps = { pair: vi.fn(), open: vi.fn(), kept: vi.fn(async () => true), ask: vi.fn(async () => ({ outcome, computer: "", port })) };
    let open!: ReturnType<typeof createRemoteOpen>;
    const view = render(() => {
        open = createRemoteOpen(() => row, deps);
        return <RemotePairPanel row={row} open={open} />;
    });
    await open.activate();
    if (outcome !== "too_old") {
        expect(screen.queryByRole("textbox")).toBeNull();
        expect(screen.queryByRole("button", { name: "Pair and watch" })).toBeNull();
    }
    return view.container.textContent ?? "";
}

describe("my own computer that this one holds no pairing to watch", () => {
    it("is told where to tick it when it is not ticked", async () => {
        const text = await clicked("not_ticked");
        expect(text).toContain("On study-pc, open the network panel");
        expect(text).toContain("Watch my agents");
    });

    it("is not told to tick what is ticked when the connection is what fails", async () => {
        const text = await clicked("unreached", 29706);
        expect(text).toContain("Can't reach study-pc. A firewall is the likely cause: allow AgentMux on port 29706 there.");
        expect(text).not.toContain("Watch my agents");
    });

    it("names no port when none is known", async () => {
        const text = await clicked("unreached");
        expect(text).toContain("Can't reach study-pc.");
        expect(text).not.toContain("firewall");
    });

    it("can still be paired by link when its AgentMux is from before lists", async () => {
        const text = await clicked("too_old");
        expect(screen.getByRole("textbox")).toBeTruthy();
        expect(screen.getByRole("button", { name: "Pair and watch" })).toBeTruthy();
        expect(text).not.toContain("Watch my agents");
    });

    it("opens the pane once the link pasted there has paired", async () => {
        const row = { section: { host: "study-pc", tier: "lan", stale: false, myComputer: "i-study" }, agent: { name: "Ada" } } as unknown as RemoteRow;
        const deps: RemoteOpenDeps = {
            pair: vi.fn(async () => ({ id: "c-study", hostname: "study-pc", address: "192.0.2.7:29705", paired_ms: 1 })),
            open: vi.fn(async () => undefined),
            kept: vi.fn(async () => true),
            ask: vi.fn(async () => ({ outcome: "too_old", computer: "", port: 0 })),
        };
        let open!: ReturnType<typeof createRemoteOpen>;
        render(() => {
            open = createRemoteOpen(() => row, deps);
            return <RemotePairPanel row={row} open={open} />;
        });
        await open.activate();
        fireEvent.input(screen.getByRole("textbox"), { target: { value: "agentmux://pair?x" } });
        fireEvent.click(screen.getByRole("button", { name: "Pair and watch" }));
        await vi.waitFor(() => expect(deps.open).toHaveBeenCalledWith("c-study", "Ada", { agentName: "Ada", provider: undefined, computerName: "study-pc" }));
        expect(deps.pair).toHaveBeenCalledWith("agentmux://pair?x");
    });

    /** A row of my own computer whose pairing changes as Fleet refreshes; asking says it is not ticked. */
    function refreshing(paired: string | undefined, kept: boolean) {
        const [pairedComputer, setPaired] = createSignal(paired);
        const row = () =>
            ({ section: { host: "study-pc", tier: "lan", stale: false, myComputer: "i-study", pairedComputer: pairedComputer() }, agent: { name: "Ada" } }) as unknown as RemoteRow;
        const deps: RemoteOpenDeps = { pair: vi.fn(), open: vi.fn(), kept: vi.fn(async () => kept), ask: vi.fn(async () => ({ outcome: "not_ticked", computer: "", port: 0 })) };
        let open!: ReturnType<typeof createRemoteOpen>;
        const view = render(() => {
            open = createRemoteOpen(row, deps);
            return <RemotePairPanel row={row()} open={open} />;
        });
        return { open, deps, setPaired, text: () => view.container.textContent ?? "" };
    }

    it("shows the line, and opens no pane, when the row's pairing is gone and it is not ticked", async () => {
        const { open, deps, text } = refreshing("c-old", false);
        await open.activate();
        expect(text()).toContain("On study-pc, open the network panel");
        expect(deps.open).not.toHaveBeenCalled();
    });

    it("drops the line for good once a pairing appears", async () => {
        const { open, setPaired, text } = refreshing(undefined, true);
        await open.activate();
        expect(text()).toContain("Watch my agents");
        setPaired("c-new");
        expect(text()).not.toContain("Watch my agents");
        setPaired(undefined);
        expect(text()).not.toContain("Watch my agents");
    });

    it("is told of a block there", async () => {
        expect(await clicked("blocked")).toContain("study-pc is not letting this computer watch it now.");
    });
});
