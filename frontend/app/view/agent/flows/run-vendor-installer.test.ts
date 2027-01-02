// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const createNewPaneBlock = vi.hoisted(() => vi.fn(async () => "block-1"));
const getPlatform = vi.hoisted(() => vi.fn(() => "linux"));
const pushNotification = vi.hoisted(() => vi.fn());
const resync = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("@/app/store/global", async (importOriginal) => {
    const real = await importOriginal<typeof import("@/app/store/global")>();
    return { ...real, atoms: { ...real.atoms, staticTabId: () => "tab-1" } };
});
vi.mock("@/app/store/rpc-api", async (importOriginal) => {
    const real = await importOriginal<typeof import("@/app/store/rpc-api")>();
    return { ...real, RpcApi: { ...real.RpcApi, ControllerResyncCommand: resync } };
});
vi.mock("@/app/store/flash-notifications", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/flash-notifications")>()),
    pushNotification,
}));
vi.mock("@/app/store/block-layout-actions", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/block-layout-actions")>()),
    createNewPaneBlock,
}));
vi.mock("@/util/platformutil", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/util/platformutil")>()),
    getPlatform,
}));

import { PROVIDERS } from "../providers/catalog";
import { runnableVendorCommand, runVendorInstaller, vendorInstallerMeta } from "./run-vendor-installer";

describe("running a vendor's own installer", () => {
    beforeEach(() => {
        createNewPaneBlock.mockReset();
        createNewPaneBlock.mockResolvedValue("block-1");
        pushNotification.mockClear();
        resync.mockClear();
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
            "cmd:runonstart": false,
            "frame:title": "Antigravity CLI",
        });
        // Closed a while after it ends.
        expect(unix["cmd:closeonexit"]).toBe(true);
        expect(unix["cmd:closeonexitdelay"]).toBe(60_000);
        const win = vendorInstallerMeta("irm https://x.test/i.ps1 | iex", "windows", "Antigravity CLI");
        expect(win).toMatchObject({ cmd: "powershell.exe", "cmd:args": ["-NoProfile", "-Command", "irm https://x.test/i.ps1 | iex"] });
    });

    it("opens the pane on the click, and nothing for a provider AgentMux may not run", async () => {
        expect(await runVendorInstaller(PROVIDERS.agy)).toBe(true);
        expect(createNewPaneBlock).toHaveBeenCalledTimes(1);
        expect(createNewPaneBlock).toHaveBeenCalledWith({
            meta: expect.objectContaining({ cmd: "/bin/sh", "cmd:args": ["-c", PROVIDERS.agy.unixInstallCommand] }),
        });
        createNewPaneBlock.mockClear();
        expect(await runVendorInstaller(PROVIDERS.opencode)).toBe(false);
        expect(createNewPaneBlock).not.toHaveBeenCalled();
    });

    // The pane's meta says not to run on start, so this one forced start is the only run it ever gets: a resync after
    // a backend restart finds "not on start" and leaves it (#49806).
    it("starts the installer once, from the click", async () => {
        expect(await runVendorInstaller(PROVIDERS.agy)).toBe(true);
        expect(resync).toHaveBeenCalledTimes(1);
        expect((resync.mock.calls[0] as unknown[])[1]).toEqual({ tabid: "tab-1", blockid: "block-1", forcerestart: true });
    });

    it("says so when the installer could not be started", async () => {
        resync.mockRejectedValueOnce(new Error("no shell"));
        expect(await runVendorInstaller(PROVIDERS.agy)).toBe(false);
        expect(pushNotification).toHaveBeenCalledWith(expect.objectContaining({ type: "error", message: "no shell" }));
    });

    it("says so when the pane could not be opened", async () => {
        createNewPaneBlock.mockRejectedValueOnce(new Error("no tab"));
        expect(await runVendorInstaller(PROVIDERS.agy)).toBe(false);
        expect(pushNotification).toHaveBeenCalledWith(expect.objectContaining({ type: "error", message: "no tab" }));
    });
});
