// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { GeminiTranslator } from "./gemini-translator";

describe("GeminiTranslator", () => {
    describe("turn boundary → session_end (fixes the never-stopping spinner)", () => {
        it("maps a success result to session_end, carrying stats tokens", () => {
            const t = new GeminiTranslator();
            expect(
                t.translate({ type: "result", status: "success", stats: { input_tokens: 800, output_tokens: 210 } }),
            ).toEqual([{ type: "session_end", stats: { input_tokens: 800, output_tokens: 210 } }]);
        });

        it("a non-success result surfaces the error before session_end", () => {
            const t = new GeminiTranslator();
            expect(
                t.translate({ type: "result", status: "error", error: { message: "quota exceeded" } }),
            ).toEqual([
                { type: "text", content: "**Error:** quota exceeded" },
                { type: "session_end", stats: {} },
            ]);
        });

        it("session_end with empty stats when stats are absent or partial", () => {
            const t = new GeminiTranslator();
            expect(t.translate({ type: "result" })).toEqual([{ type: "session_end", stats: {} }]);
            expect(t.translate({ type: "result", stats: { input_tokens: 5 } })).toEqual([
                { type: "session_end", stats: { input_tokens: 5 } },
            ]);
        });

        it("init is still a no-content lifecycle event", () => {
            const t = new GeminiTranslator();
            expect(t.translate({ type: "init", model: "gemini-2.5-pro" })).toEqual([]);
        });
    });

    describe("content unchanged by the fix", () => {
        it("assistant message delta → text", () => {
            const t = new GeminiTranslator();
            expect(t.translate({ type: "message", role: "assistant", content: "hi" })).toEqual([
                { type: "text", content: "hi" },
            ]);
            // user-role messages are not surfaced
            expect(t.translate({ type: "message", role: "user", content: "x" })).toEqual([]);
        });

        it("tool_use → tool_call", () => {
            const t = new GeminiTranslator();
            expect(
                t.translate({ type: "tool_use", tool_name: "Bash", tool_id: "t1", parameters: { cmd: "ls" } }),
            ).toEqual([{ type: "tool_call", tool: "Bash", id: "t1", params: { cmd: "ls" } }]);
        });
    });
});

describe("GeminiTranslator — user message echo", () => {
    // The Gemini CLI echoes each prompt into the transcript as
    // {"type":"message","role":"user"}. Live, the pane already shows the
    // message optimistically, so the echo must not add a second copy; on
    // replay (history restore) the echo is the only record of what the user
    // said, and dropping it made every user message vanish on reload.
    it("live: the echo produces nothing (the optimistic node is already shown)", () => {
        const t = new GeminiTranslator();
        expect(t.translate({ type: "message", role: "user", content: "hello" })).toEqual([]);
    });

    it("replay: the echo becomes a user_message", () => {
        const t = new GeminiTranslator({ replay: true });
        const out = t.translate({ type: "message", role: "user", content: "hello" });
        expect(out).toHaveLength(1);
        expect(out[0]).toMatchObject({ type: "user_message", message: "hello" });
    });

    it("replay: an empty or non-string echo produces nothing", () => {
        const t = new GeminiTranslator({ replay: true });
        expect(t.translate({ type: "message", role: "user", content: "" })).toEqual([]);
        expect(t.translate({ type: "message", role: "user" })).toEqual([]);
    });

    // As srv announces an echo it matched to a delivery: signed, and not yet marked `verified`, which a read adds.
    const echo = (amx: Record<string, unknown>) => ({ type: "message", role: "user", content: "hello", amx: { v: 1, sig: "00", ...amx } });
    const agent = { kind: "agent", from: "agent1" };

    it("live: the echo of a message no pane showed gets its row, from the recorded sender", () => {
        const row = { type: "user_message", message: "hello", origin: agent, timestamp: expect.any(Number) };
        expect(new GeminiTranslator().translate(echo({ via: "inject", origin: agent }))).toEqual([row]);
        // The same line read back from the file, to fill a gap: `verified` in place of the signature.
        const read = { type: "message", role: "user", content: "hello", amx: { v: 1, verified: true, via: "inject", origin: agent } };
        expect(new GeminiTranslator().translate(read)).toEqual([row]);
    });

    it.each(["user", "system"])("live: an echo of kind %s that the pane showed adds no second row", (kind) => {
        expect(new GeminiTranslator().translate(echo({ origin: { kind } }))).toEqual([]);
    });

    it("live: a message from a paired device is shown, the person's own too", () => {
        const origin = { kind: "user" };
        const out = new GeminiTranslator().translate(echo({ via: "viewer", device: "phone", origin }));
        expect(out).toEqual([{ type: "user_message", message: "hello", origin, fromDevice: "phone", timestamp: expect.any(Number) }]);
    });

    it("live: a line srv neither signed nor verified is never the person's row", () => {
        const out = new GeminiTranslator().translate({ type: "message", role: "user", content: "hello", amx: { v: 1, via: "inject", origin: { kind: "user" } } });
        expect(out).toEqual([{ type: "user_message", message: "hello", untyped: true, timestamp: expect.any(Number) }]);
    });
});
