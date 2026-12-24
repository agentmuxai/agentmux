// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { expect, it } from "vitest";

// The terminal's grapheme addon reads its table through `.buffer`: see test/vitest-buffer-pool.ts.
it("a small Buffer owns its memory, so the grapheme addon reads its own table", async () => {
    const small = Buffer.from("AAAA", "base64");
    expect([small.byteOffset, small.buffer.byteLength]).toEqual([0, 3]);
    await expect(import("@xterm/addon-unicode-graphemes")).resolves.toHaveProperty("UnicodeGraphemesAddon");
});
