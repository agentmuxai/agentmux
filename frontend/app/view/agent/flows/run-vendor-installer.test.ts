// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const createBlock = vi.hoisted(() => vi.fn(async () => "block-1"));
const getPlatform = vi.hoisted(() => vi.fn(() => "linux"));
const pushNotification = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/flash-notifications", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/flash-notifications")>()),
    pushNotification,
}));
vi.mock("@/app/store/block-layout-actions", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/block-layout-actions")>()),
    createBlock,
}));
vi.mock("@/util/platformutil", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/util/platformutil")>()),
    getPlatform,
}));

import { PROVIDERS } from "../providers/catalog";
import { runnableVendorCommand, runVendorInstaller, vendorInstallerMeta } from "./run-vendor-installer";

describe("running a vendor's own installer", () => {
    beforeEach(() => {
        createBlock.mockReset();
        createBlock.mockResolvedValue("block-1");
        pushNotification.mockClear();
        getPlatform.mockReturnValue("linux");
    });

    it("only Antigravity CLI is run for the person; the others show their command to copy", () => {
        const runnable = Object.values(PROVIDERS)
            .filter((p) => p.vendorInstallerRunnable)
            .map((p) => p.id);
        expect(runnable).toEqual(["agy"]);
        expect(runnableVendorCommand(PROVIDERS.agy, "linux")).toBe("curl -fsSL https://antigravity.google/cli/install.sh | bash");
        expect(runnableVendorCommand(PROVIDERS.agy, "windows")).toBe("irm https://antigravity.google/cli/install.ps1 | iex");
        expect(runnableVendorCommand(PROVIDERS.opencode, "linux")).toBe("");
        expect(runnableVendorCommand(undefined, "linux")).toBe("");
    });

    it("runs the command as written in a shell, in a terminal pane that stays open", () => {
        const unix = vendorInstallerMeta("curl -fsSL https://x.test/i.sh | bash", "macos", "Antigravity CLI");
        expect(unix).toMatchObject({
            view: "term",
            controller: "cmd",
            cmd: "/bin/sh",
            "cmd:args": ["-c", "curl -fsSL https://x.test/i.sh | bash"],
            "cmd:interactive": true,
            "cmd:runonstart": true,
            "frame:title": "Antigravity CLI",
        });
        // Closed a while after it ends, so a saved pane is never restored and run again without a click.
        expect(unix["cmd:closeonexit"]).toBe(true);
        expect(unix["cmd:closeonexitdelay"]).toBe(60_000);
        const win = vendorInstallerMeta("irm https://x.test/i.ps1 | iex", "windows", "Antigravity CLI");
        expect(win).toMatchObject({ cmd: "powershell.exe", "cmd:args": ["-NoProfile", "-Command", "irm https://x.test/i.ps1 | iex"] });
    });

    it("opens the pane on the click, and nothing for a provider AgentMux may not run", async () => {
        expect(await runVendorInstaller(PROVIDERS.agy)).toBe(true);
        expect(createBlock).toHaveBeenCalledTimes(1);
        expect(createBlock).toHaveBeenCalledWith({
            meta: expect.objectContaining({ cmd: "/bin/sh", "cmd:args": ["-c", PROVIDERS.agy.unixInstallCommand] }),
        });
        createBlock.mockClear();
        expect(await runVendorInstaller(PROVIDERS.opencode)).toBe(false);
        expect(createBlock).not.toHaveBeenCalled();
    });

    it("says so when the pane could not be opened", async () => {
        createBlock.mockRejectedValueOnce(new Error("no tab"));
        expect(await runVendorInstaller(PROVIDERS.agy)).toBe(false);
        expect(pushNotification).toHaveBeenCalledWith(expect.objectContaining({ type: "error", message: "no tab" }));
    });
});
