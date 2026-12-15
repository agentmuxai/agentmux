// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { museSandboxSetupMeta } from "./run-muse-sandbox-setup";

describe("the pane that runs Muse's sandbox setup", () => {
    it("runs Muse's own binary with the setup arguments and no shell around it", () => {
        const meta = museSandboxSetupMeta("C:/cli/muse/1.4.14/bin/muse.exe", "Muse Code sandbox setup");
        expect(meta.view).toBe("term");
        expect(meta.cmd).toBe("C:/cli/muse/1.4.14/bin/muse.exe");
        expect(meta["cmd:args"]).toEqual(["sandbox", "windows", "setup"]);
        expect(meta["cmd:runonstart"]).toBe(true);
    });

    it("closes itself after a minute, so a pane saved with the tab never asks for administrator approval unasked", () => {
        const meta = museSandboxSetupMeta("muse", "t");
        expect(meta["cmd:closeonexit"]).toBe(true);
        expect(meta["cmd:closeonexitdelay"]).toBe(60_000);
    });
});
