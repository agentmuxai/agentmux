// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// A step's `env:` block is printed at the top of its log, and the log of a public repository is public. A value a job makes
// itself (not a GitHub secret, which is masked on its own) and then puts in the job's environment must be masked first, or
// every later step prints it. The temporary keychain's password is such a value, in the two workflows that sign on macOS.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const WORKFLOWS = ["build-macos.yml", "build-server-package.yml"];

describe.each(WORKFLOWS)("%s", (file) => {
    const source = readFileSync(join(ROOT, ".github/workflows", file), "utf8").replace(/\r\n/g, "\n");
    const lines = source.split("\n");

    it("masks the keychain password before it writes it to the job's environment", () => {
        const writes = lines.flatMap((l, i) => (/echo "KEYCHAIN_PASS=\$KEYCHAIN_PASS" >> "\$GITHUB_ENV"/.test(l) ? [i] : []));
        expect(writes.length).toBeGreaterThan(0);
        for (const write of writes) {
            const masks = lines.flatMap((l, i) => (/echo "::add-mask::\$KEYCHAIN_PASS"/.test(l) ? [i] : []));
            expect(
                masks.some((m) => m < write && write - m < 10),
                `${file}:${write + 1}`,
            ).toBe(true);
        }
    });

    it("writes no other secret-like value to the job's environment without masking it", () => {
        for (const [i, l] of lines.entries()) {
            const m = /echo "([A-Z0-9_]*(PASS|PASSWORD|SECRET|TOKEN)[A-Z0-9_]*)=\$[^"]*" >> "\$GITHUB_ENV"/.exec(l);
            if (!m) continue;
            const name = m[1];
            const before = lines.slice(Math.max(0, i - 10), i).join("\n");
            expect(before, `${file}:${i + 1} ${name}`).toMatch(new RegExp(`::add-mask::\\$\\{?${name}\\b`));
        }
    });
});
