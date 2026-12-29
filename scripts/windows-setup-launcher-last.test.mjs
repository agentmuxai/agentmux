// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0
//
// A Windows setup that is killed, or loses power, part way must leave something that starts: the old launcher and the old
// version's folder. So the new agentmux.exe lands only after runtime\<version>\ is whole, and the old one is moved aside only
// then. The real run is scripts/test-installer-running.ps1, which needs Inno Setup.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const script = readFileSync(join(ROOT, "packaging/windows/agentmux.iss"), "utf8").replace(/\r\n/g, "\n");
const files = /^\[Files\]\n([^]*?)^\[/m.exec(script)[1].split("\n").filter((line) => line.startsWith("Source:"));
const launcherAt = files.findIndex((line) => line.includes("{#SourceDir}\\agentmux.exe"));
const runtimeAt = files.findIndex((line) => line.includes("{#SourceDir}\\runtime\\*"));

describe("the order in which the Windows setup replaces the program", () => {
    it("copies the launcher after its version's folder", () => {
        expect(runtimeAt).toBeGreaterThanOrEqual(0);
        expect(launcherAt).toBeGreaterThan(runtimeAt);
    });

    it("moves the old launcher aside only when the new one is about to be copied", () => {
        expect(files[launcherAt]).toContain("BeforeInstall: MoveLauncherAside");
        const atStart = /if CurStep = ssInstall then\n([^]*?)\n  end\n/.exec(script)[1].replace(/\/\/.*$/gm, "");
        expect(atStart).toContain("LauncherStays := not LauncherCanBeMoved;");
        expect(atStart).not.toMatch(/\bMoveLauncherAside\b/);
    });
});
