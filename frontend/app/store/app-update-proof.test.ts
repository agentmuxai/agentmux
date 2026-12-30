// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** srv tells only the proven window what a restart stops, so a window that just opened asks after its proof. */

import { describe, expect, it, vi } from "vitest";

const updateStatus = vi.fn(async () => ({}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AppUpdateStatusCommand: () => updateStatus() },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { loadAppUpdate } from "@/app/store/app-update";
import { expectOperatorProof, proveOperatorConnection, resetOperatorProofForTests } from "@/app/store/operator-proof";

describe("loadAppUpdate", () => {
    it("asks for the status once the connection's proof has settled", async () => {
        resetOperatorProofForTests();
        expectOperatorProof();
        const loaded = loadAppUpdate();
        await new Promise((r) => setTimeout(r, 0));
        expect(updateStatus).not.toHaveBeenCalled();

        // No host to vouch: the proof settles at once, and the status is still asked for.
        await proveOperatorConnection({} as Parameters<typeof proveOperatorConnection>[0]);
        await loaded;
        expect(updateStatus).toHaveBeenCalledTimes(1);
    });
});
