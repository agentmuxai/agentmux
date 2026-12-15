// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { parseMuseSandboxState } from "./muse-sandbox-state";

const NOT_SET_UP = [
    "backend=windows_elevated",
    "status=setup_required",
    "reason=sandbox users are not ready",
    "sandbox_users_ready=false",
    "capabilities_ready=false",
    "restricted_network_required=true",
    "wfp_ready=false",
].join("\r\n");

describe("what the sandbox check says", () => {
    it("reads the check of a computer that was never set up", () => {
        expect(parseMuseSandboxState(NOT_SET_UP)).toBe("setup_required");
    });

    it("says set up only when the check says nothing is left to do", () => {
        const done = ["backend=windows_elevated", "status=ready", "sandbox_users_ready=true", "capabilities_ready=true", "restricted_network_required=true", "wfp_ready=true"].join("\n");
        expect(parseMuseSandboxState(done)).toBe("ready");
        expect(parseMuseSandboxState(done.replace("wfp_ready=true", "wfp_ready=false"))).toBe("unknown");
        expect(parseMuseSandboxState(done.replace("restricted_network_required=true", "restricted_network_required=false").replace("wfp_ready=true", "wfp_ready=false"))).toBe("ready");
    });

    it("claims nothing from a status that says the check itself failed", () => {
        const failed = ["status=error", "sandbox_users_ready=true", "capabilities_ready=true", "restricted_network_required=false"].join("\n");
        expect(parseMuseSandboxState(failed)).toBe("unknown");
    });

    it("claims nothing from output that is not the check's", () => {
        expect(parseMuseSandboxState("")).toBe("unknown");
        expect(parseMuseSandboxState("unknown sandbox command `check`")).toBe("unknown");
        expect(parseMuseSandboxState("sandbox_users_ready=true\ncapabilities_ready=true")).toBe("unknown");
    });
});
