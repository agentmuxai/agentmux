// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The panel under another computer's row (swarm-remote-open-ui.tsx) for one of my own computers that has not ticked
// Watch: it says where to tick it there, and offers no link to paste.

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RemoteRow } from "./swarm-remote";
import { createRemoteOpen, RemotePairPanel } from "./swarm-remote-open-ui";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/view/agent/open-remote-pane", () => ({ openRemotePane: vi.fn() }));

afterEach(cleanup);

describe("my own computer that has not ticked Watch", () => {
    it("is told where to tick it, with no pairing link and no Pair and watch", async () => {
        const row = { section: { host: "study-pc", tier: "lan", stale: false, myComputer: true }, agent: { name: "Ada" } } as unknown as RemoteRow;
        let open!: ReturnType<typeof createRemoteOpen>;
        const view = render(() => {
            open = createRemoteOpen(() => row);
            return <RemotePairPanel row={row} open={open} />;
        });
        await open.activate();
        expect(view.container.textContent).toContain("On study-pc, open the network panel");
        expect(view.container.textContent).toContain("Watch my agents");
        expect(screen.queryByRole("textbox")).toBeNull();
        expect(screen.queryByRole("button", { name: "Pair and watch" })).toBeNull();
    });
});
