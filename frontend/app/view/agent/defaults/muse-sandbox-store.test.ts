// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const platform = vi.hoisted(() => ({ windows: true }));
const read = vi.hoisted(() => vi.fn());

vi.mock("@/util/platformutil", () => ({ getPlatform: () => (platform.windows ? "win32" : "linux") }));
vi.mock("./muse-sandbox-state", () => ({ readMuseSandboxState: read }));

import { museSandboxBlocksCreate, museSandboxSetupNeeded, museSandboxState, refreshMuseSandbox, resetMuseSandboxForTest, watchMuseSandboxUntilReady } from "./muse-sandbox-store";

describe("Create waits for Muse's Windows sandbox setup", () => {
    beforeEach(() => {
        platform.windows = true;
        read.mockReset();
        resetMuseSandboxForTest();
    });
    afterEach(() => vi.useRealTimers());

    it("waits while the check says the setup is to be done, and opens once it says set up", async () => {
        read.mockResolvedValueOnce("setup_required");
        await refreshMuseSandbox();
        expect(museSandboxBlocksCreate()).toBe(true);
        read.mockResolvedValueOnce("ready");
        await refreshMuseSandbox();
        expect(museSandboxBlocksCreate()).toBe(false);
    });

    it("waits while the check is still running", async () => {
        let finish: (v: string) => void = () => {};
        read.mockReturnValueOnce(new Promise((r) => (finish = r)));
        const pending = refreshMuseSandbox();
        expect(museSandboxState()).toBe("checking");
        expect(museSandboxBlocksCreate()).toBe(true);
        finish("ready");
        await pending;
        expect(museSandboxBlocksCreate()).toBe(false);
    });

    it("never locks out a computer whose check cannot be read", async () => {
        read.mockResolvedValueOnce("unknown");
        await refreshMuseSandbox();
        expect(museSandboxBlocksCreate()).toBe(false);
    });

    it("a quiet poll whose read failed keeps the last known answer", async () => {
        read.mockResolvedValueOnce("setup_required");
        await refreshMuseSandbox();
        expect(museSandboxBlocksCreate()).toBe(true);
        read.mockResolvedValueOnce("unknown");
        expect(await refreshMuseSandbox(true)).toBe("unknown");
        expect(museSandboxState()).toBe("setup_required");
        expect(museSandboxBlocksCreate()).toBe(true);
        // A deliberate read still replaces the known answer, even with an unreadable one.
        read.mockResolvedValueOnce("unknown");
        await refreshMuseSandbox();
        expect(museSandboxState()).toBe("unknown");
        expect(museSandboxBlocksCreate()).toBe(false);
    });

    it("a quiet failed poll while a deliberate read is in flight settles unknown, not checking", async () => {
        let finish: (v: string) => void = () => {};
        read.mockReturnValueOnce(new Promise((r) => (finish = r)));
        read.mockResolvedValueOnce("unknown");
        const deliberate = refreshMuseSandbox();
        expect(museSandboxState()).toBe("checking");
        // The quiet poll supersedes the deliberate read; its failed read must not strand the state at "checking".
        expect(await refreshMuseSandbox(true)).toBe("unknown");
        expect(museSandboxState()).toBe("unknown");
        expect(museSandboxBlocksCreate()).toBe(false);
        // The superseded deliberate read settling late changes nothing.
        finish("ready");
        await deliberate;
        expect(museSandboxState()).toBe("unknown");
    });

    it("blocks nothing off Windows, where there is no setup", async () => {
        platform.windows = false;
        read.mockResolvedValueOnce("setup_required");
        await refreshMuseSandbox();
        expect(museSandboxBlocksCreate()).toBe(false);
        expect(museSandboxSetupNeeded()).toBe(false);
    });

    it("says Setup needed only after the check says so on Windows", async () => {
        expect(museSandboxSetupNeeded()).toBe(false);
        read.mockResolvedValueOnce("setup_required");
        await refreshMuseSandbox();
        expect(museSandboxSetupNeeded()).toBe(true);
        read.mockResolvedValueOnce("ready");
        await refreshMuseSandbox();
        expect(museSandboxSetupNeeded()).toBe(false);
    });

    it("an older read that ends late does not undo a newer one", async () => {
        let first: (v: string) => void = () => {};
        read.mockReturnValueOnce(new Promise((r) => (first = r)));
        read.mockResolvedValueOnce("ready");
        const older = refreshMuseSandbox();
        await refreshMuseSandbox();
        first("setup_required");
        await older;
        expect(museSandboxState()).toBe("ready");
    });

    it("reads again every few seconds after the setup starts, and stops once it is set up", async () => {
        vi.useFakeTimers();
        read.mockResolvedValueOnce("setup_required").mockResolvedValueOnce("ready");
        resetMuseSandboxForTest("setup_required");
        watchMuseSandboxUntilReady();
        await vi.advanceTimersByTimeAsync(4100);
        expect(museSandboxBlocksCreate()).toBe(true);
        await vi.advanceTimersByTimeAsync(4100);
        expect(museSandboxBlocksCreate()).toBe(false);
        await vi.advanceTimersByTimeAsync(20_000);
        expect(read).toHaveBeenCalledTimes(2);
    });

    it("stops reading when the notice is gone", async () => {
        vi.useFakeTimers();
        read.mockResolvedValue("setup_required");
        const stop = watchMuseSandboxUntilReady();
        stop();
        await vi.advanceTimersByTimeAsync(30_000);
        expect(read).not.toHaveBeenCalled();
    });
});
