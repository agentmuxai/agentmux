// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { noShotKey, splitRefs } from "./vault-history-refs";

const HASH = "a".repeat(64);

describe("splitRefs", () => {
    it("takes a sign-in's picture out of the references as the file name the host reads back", () => {
        expect(splitRefs([`shot:${HASH}`, "#27968"])).toEqual({ file: `${HASH}.png`, noShot: "", others: ["#27968"] });
    });

    it("says why a step has no picture", () => {
        const refs = splitRefs(["noshot:no picture of the pane: the host returned no image"]);
        expect(refs.file).toBe("");
        expect(refs.noShot).toBe("no picture of the pane: the host returned no image");
    });

    it("names the cause of a missing picture from what was recorded, cut off or not", () => {
        const recorded: [string, string][] = [
            ["AgentMux couldn't check this page for password, card or tax-ID fields, so the screenshot isn't returned: take a", "Unchecked"],
            ["couldn't black out the secret fields on this page, so the screenshot isn't returned: read the image", "Mask"],
            ["no picture of the pane: it took longer than 2 seconds", "Slow"],
            ["no picture of the pane: the host returned no image", "Empty"],
            ["no picture of the pane: this pane is not on screen (viewport 0x0)", "Hidden"],
            ["host error: connection refused (os error 111)", "Other"],
        ];
        for (const [why, cause] of recorded) expect(noShotKey(why)).toBe(`vault.history.noShot${cause}`);
    });

    it("never turns a malformed reference into a file name", () => {
        for (const bad of ["shot:../../etc/passwd", "shot:ABCDEF", `shot:${HASH}x`, "shot:", `shot:${"a".repeat(63)}`]) {
            const refs = splitRefs([bad]);
            expect(refs.file).toBe("");
            expect(refs.others).toEqual([bad]);
        }
    });

    it("keeps rows with no picture reference as they were", () => {
        expect(splitRefs(["#1", "https://example.com/pr/1"])).toEqual({ file: "", noShot: "", others: ["#1", "https://example.com/pr/1"] });
    });
});
