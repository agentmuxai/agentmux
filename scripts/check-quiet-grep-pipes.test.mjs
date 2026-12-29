// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";
import { quietGrepPipes, scan, usesPipefail } from "./check-quiet-grep-pipes.mjs";

describe("check-quiet-grep-pipes", () => {
    it("finds a pipeline that ends in a quiet grep, however the option is written", () => {
        for (const line of [
            'echo "$info" | grep -q "Authority="',
            'if ! printf "%s" "$x" | grep -Eq \'^a$\'; then',
            "read_syms | grep -qE \"$PATTERN\"",
            "cmd 2>&1 | grep -i -q x",
            "cmd | grep --quiet x",
            "cmd |& grep -qF x",
        ]) {
            expect(quietGrepPipes(line), line).toEqual([1]);
        }
        expect(quietGrepPipes("dpkg-deb --contents x.deb |\n  grep -q opt/tiny")).toEqual([2]);
    });

    it("leaves alone a grep that has its input without a pipeline", () => {
        for (const line of [
            'grep -q "Authority=" <<< "$info"',
            'grep -q . < <(read_syms)',
            'grep -q x <<< "$(cmd | sort)"',
            '[ "$n" -eq 1 ] || grep -q x file',
            'cmd | grep -c . ; [ $? -eq 0 ]',
            "# echo \"$x\" | grep -q y",
            "apt-cache madison a | grep -qx \"$V\"' ;; # quiet-grep: run by sh, no pipefail",
        ]) {
            expect(quietGrepPipes(line), line).toEqual([]);
        }
        expect(quietGrepPipes("        run: |\n          grep -q x file")).toEqual([]);
    });

    it("only asks it of a script that runs with pipefail", () => {
        expect(usesPipefail("a.sh", "set -euo pipefail\n")).toBe(true);
        expect(usesPipefail("a.yml", "    shell: bash\n")).toBe(true);
        expect(usesPipefail("a.sh", "#!/bin/sh\nset -eu\n")).toBe(false);
    });

    it("finds none in this repository's workflows and scripts", () => {
        expect(scan()).toEqual([]);
    });
});
