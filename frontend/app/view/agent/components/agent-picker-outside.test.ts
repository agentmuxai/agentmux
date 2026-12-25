// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The New agent intro's list of what AgentMux does outside its folders: the command is on the PATH only where the
// install puts it there.

import { describe, expect, it } from "vitest";
import { onSrvInfo } from "@/app/store/srv-info";
import { outsideLines } from "./agent-picker-outside";

const path = (platform: string, serverKind: string) => {
    onSrvInfo({ version: "1", platform, serverKind });
    return outsideLines().map((key) => key.split(".").pop()!).filter((name) => name.startsWith("path"));
};

describe("the PATH line", () => {
    it("says which install puts the command there for a desktop app, since not every one does", () => {
        // An AppImage and the portable archive put nothing on the PATH; neither does the Windows installer.
        expect(path("linux", "desktop")).toEqual(["pathPackage"]);
        expect(path("darwin", "desktop")).toEqual(["pathHomebrew"]);
        expect(path("win32", "desktop")).toEqual([]);
    });

    it("is unqualified for Headless, whose install script puts it there on every system", () => {
        for (const platform of ["linux", "darwin", "win32"]) expect(path(platform, "headless"), platform).toEqual(["path"]);
    });
});
