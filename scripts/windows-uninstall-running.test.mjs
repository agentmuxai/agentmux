// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0
//
// The Windows uninstaller removes runtime\ as a whole, so it must say that AgentMux is running before it removes anything
// (docs/specs/SPEC_RUNTIME_FOLDER_PER_VERSION_2026_12_19.md section 5). The real run is scripts/test-installer-running.ps1,
// which needs Inno Setup; this keeps the script from losing the check where that compiler is not installed.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const script = readFileSync(join(ROOT, "packaging/windows/running-instances.iss"), "utf8").replace(/\r\n/g, "\n");

/** The body of a top-level Pascal function, up to its own unindented `end;`, without `//` comments. */
const body = (name) =>
    new RegExp(`^function ${name}\\b[^]*?^end;`, "m").exec(script)?.[0].replace(/\/\/.*$/gm, "") ?? "";

describe("the Windows uninstaller and a running AgentMux", () => {
    it("looks for a program of any version before it removes anything", () => {
        expect(body("InitializeUninstall")).toContain("RunningAfterWaiting(Patience, True)");
    });

    it("counts every version folder and a launcher moved aside", () => {
        const check = body("RunningFromInstall");
        expect(check).toContain("Dir + 'runtime\\'");
        expect(check).toContain("'agentmux.exe.old-'");
    });

    it("calls nothing that only setup has, which fails at run time in the uninstaller", () => {
        const uninstall = body("InitializeUninstall");
        expect(uninstall).not.toBe("");
        expect(uninstall).not.toMatch(/WizardSilent|StopIfAgentMuxRuns|\bAbort\b/);
    });
});
