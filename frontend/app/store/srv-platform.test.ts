// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The page may run on another system than the server its agents run on (a browser). What runs on the server goes by the
// server's system; what the person presses goes by the browser's.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const createNewPaneBlock = vi.hoisted(() => vi.fn(async () => "block-1"));
vi.mock("@/app/store/block-layout-actions", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/block-layout-actions")>()),
    createNewPaneBlock,
}));
// The installer's one start goes to the server, from the tab the person is on.
const resync = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("@/app/store/rpc-api", async (importOriginal) => {
    const real = await importOriginal<typeof import("@/app/store/rpc-api")>();
    return { ...real, RpcApi: { ...real.RpcApi, ControllerResyncCommand: resync } };
});
vi.mock("@/app/store/global", async (importOriginal) => {
    const real = await importOriginal<typeof import("@/app/store/global")>();
    return { ...real, atoms: { ...real.atoms, staticTabId: () => "tab-1" } };
});

import { museSandboxNote } from "@/app/view/agent/defaults/muse-sandbox-note";
import { museSandboxBlocksCreate, museSandboxSetupNeeded, resetMuseSandboxForTest } from "@/app/view/agent/defaults/muse-sandbox-store";
import { runVendorInstaller } from "@/app/view/agent/flows/run-vendor-installer";
import { PROVIDERS } from "@/app/view/agent/providers/catalog";
import { codexModeFor, codexModes, codexSandbox } from "@/app/view/agent/runtime-capabilities";
import { runsWhenOpenedByOs } from "@/app/view/files/files-open";
import { windowsNames } from "@/app/view/files/files-model";
import { appPlatform } from "@/app/view/skill/skill-app-model";
import { isModKey, isWindows, setPlatform } from "@/util/platformutil";
import { onSrvInfo, srvPlatform } from "./srv-info";
import { currentPlatform } from "./toolchain-catalog";

const server = (platform: string) => onSrvInfo({ version: "0.0.1", platform });

beforeEach(() => {
    createNewPaneBlock.mockClear();
    resync.mockClear();
});
afterEach(() => {
    server("");
    setPlatform("darwin");
    resetMuseSandboxForTest();
});

describe("a Windows browser on a Linux server", () => {
    beforeEach(() => {
        setPlatform("win32");
        server("linux");
    });

    it("runs a vendor's installer in the server's shell", async () => {
        expect(await runVendorInstaller(PROVIDERS.agy)).toBe(true);
        expect(createNewPaneBlock).toHaveBeenCalledWith({
            meta: expect.objectContaining({ cmd: "/bin/sh", "cmd:args": ["-c", PROVIDERS.agy.unixInstallCommand] }),
        });
        expect(resync).toHaveBeenCalledTimes(1);
        expect(currentPlatform()).toBe("linux");
    });

    it("keeps Codex's Workspace write, in the menu and in the turn", () => {
        expect(codexSandbox("acceptEdits")).toBe("workspace-write");
        expect(codexModes()).toHaveLength(3);
        expect(codexModeFor("acceptEdits").value).toBe("acceptEdits");
    });

    it("asks for no Windows setup before a Muse agent", () => {
        resetMuseSandboxForTest("setup_required");
        expect(museSandboxBlocksCreate()).toBe(false);
        expect(museSandboxSetupNeeded()).toBe(false);
        expect(museSandboxNote()).toContain("Bubblewrap");
    });

    it("asks before opening what the server's system runs, not what the browser's does", () => {
        expect(runsWhenOpenedByOs("start.desktop")).toBe(true);
        expect(runsWhenOpenedByOs("build.bat")).toBe(false);
    });

    it("allows the file names the server allows", () => {
        expect(windowsNames()).toBe(false);
    });

    it("says where a skill was verified for the system it runs on", () => {
        expect(appPlatform()).toBe("linux");
    });

    it("keeps the browser's own keys", () => {
        expect(isWindows()).toBe(true);
        expect(isModKey({ metaKey: false, ctrlKey: true })).toBe(true);
    });
});

describe("a Mac browser on a Windows server", () => {
    it("gets what Windows needs", () => {
        setPlatform("darwin");
        server("win32");
        expect(currentPlatform()).toBe("windows");
        expect(codexSandbox("acceptEdits")).toBe("read-only");
        resetMuseSandboxForTest("setup_required");
        expect(museSandboxBlocksCreate()).toBe(true);
        expect(runsWhenOpenedByOs("build.bat")).toBe(true);
        expect(runsWhenOpenedByOs("run.command")).toBe(false);
        expect(windowsNames()).toBe(true);
        expect(appPlatform()).toBe("windows");
    });
});

describe("a server that has not said its system", () => {
    it("is taken to be the page's own", () => {
        setPlatform("win32");
        server("");
        expect(srvPlatform()).toBe("win32");
        server("plan9");
        expect(srvPlatform()).toBe("win32");
    });
});
