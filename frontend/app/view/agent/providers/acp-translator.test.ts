// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { ClaudeCodeStreamParser } from "../stream-parser";
import { AcpTranslator } from "./acp-translator";
import { PROVIDERS } from "./catalog";
import { createTranslator } from "./translator-factory";

// Frames as srv writes them to the transcript: whole JSON-RPC lines. Shapes
// from https://agentclientprotocol.com/protocol/prompt-turn and /tool-calls.
const update = (u: Record<string, unknown>) => ({
    jsonrpc: "2.0",
    method: "session/update",
    params: { sessionId: "sess_abc123def456", update: u },
});

describe("AcpTranslator — standard session/update", () => {
    it("renders an agent message chunk's text block", () => {
        const t = new AcpTranslator();
        const ev = t.translate(
            update({ sessionUpdate: "agent_message_chunk", messageId: "msg_1", content: { type: "text", text: "I'll analyze your code." } }),
        );
        expect(ev).toEqual([{ type: "text", content: "I'll analyze your code." }]);
    });

    it("renders a thought chunk as thinking, and skips non-text blocks", () => {
        const t = new AcpTranslator();
        expect(t.translate(update({ sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "Hmm." } }))).toEqual([
            { type: "thinking", content: "Hmm." },
        ]);
        expect(t.translate(update({ sessionUpdate: "agent_message_chunk", content: { type: "image", data: "…" } }))).toEqual([]);
    });

    it("starts a tool call named by its title, with its raw input, and ends it on completed", () => {
        const t = new AcpTranslator();
        const call = t.translate(
            update({ sessionUpdate: "tool_call", toolCallId: "call_001", title: "Analyzing Python code", kind: "other", status: "pending", rawInput: { path: "a.py" } }),
        );
        expect(call).toHaveLength(1);
        expect(call[0]).toMatchObject({ type: "tool_call", tool: "Analyzing Python code", id: "call_001", params: { path: "a.py" } });
        // In progress: nothing yet.
        expect(t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "call_001", status: "in_progress" }))).toEqual([]);
        const done = t.translate(
            update({
                sessionUpdate: "tool_call_update",
                toolCallId: "call_001",
                status: "completed",
                content: [{ type: "content", content: { type: "text", text: "Analysis complete:\n- No syntax errors found" } }],
            }),
        );
        expect(done).toHaveLength(1);
        expect(done[0]).toMatchObject({ type: "tool_result", id: "call_001", status: "success" });
        expect(JSON.stringify(done[0])).toContain("No syntax errors found");
        // A repeated completion doesn't end it twice.
        expect(t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "call_001", status: "completed" }))).toEqual([]);
    });

    it("a failed call ends as failed, with its raw output when there is no content", () => {
        const t = new AcpTranslator();
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "c2", title: "Run tests", kind: "execute", status: "pending" }));
        const [r] = t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "c2", status: "failed", rawOutput: { exitCode: 1 } }));
        expect(r).toMatchObject({ type: "tool_result", id: "c2", status: "failed" });
        expect(JSON.stringify(r)).toContain("exitCode");
    });

    it("renders diff and terminal content", () => {
        const t = new AcpTranslator();
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "c3", title: "Edit config", kind: "edit", status: "pending" }));
        const [r] = t.translate(
            update({
                sessionUpdate: "tool_call_update",
                toolCallId: "c3",
                status: "completed",
                content: [
                    { type: "diff", path: "/p/config.json", oldText: "{}", newText: '{"debug": true}' },
                    { type: "terminal", terminalId: "term_xyz789" },
                ],
            }),
        );
        const s = JSON.stringify(r);
        expect(s).toContain("/p/config.json");
        expect(s).toContain("debug");
        expect(s).toContain("term_xyz789");
    });

    // The ACP terminal extension: the command's output is in `_meta.terminal_output` (`{ terminal_id, data }`) and the
    // `terminal` content item names only the terminal. (Frames built from that shape; no capture of Pi's own was kept.)
    describe("terminal output in _meta.terminal_output", () => {
        const started = (t: AcpTranslator, id: string) =>
            t.translate(update({ sessionUpdate: "tool_call", toolCallId: id, title: "Run ls", kind: "execute", status: "in_progress", content: [{ type: "terminal", terminalId: "term_1" }], _meta: { terminal_info: { terminal_id: "term_1" } } }));

        it("shows the output of a call whose final frame carries it with only a terminal content item", () => {
            const t = new AcpTranslator();
            started(t, "t1");
            const [r] = t.translate(
                update({
                    sessionUpdate: "tool_call_update",
                    toolCallId: "t1",
                    status: "completed",
                    content: [{ type: "terminal", terminalId: "term_1" }],
                    _meta: { terminal_output: { terminal_id: "term_1", data: "a.txt\nb.txt\n" }, terminal_exit: { terminal_id: "term_1", exit_code: 0 } },
                }),
            );
            expect(r).toMatchObject({ type: "tool_result", id: "t1", status: "success" });
            expect(JSON.stringify(r)).toContain("a.txt");
            expect(JSON.stringify(r)).toContain("b.txt");
            expect(JSON.stringify(r)).not.toContain("[terminal term_1]");
        });

        it("shows the output of a call that has no content at all", () => {
            const t = new AcpTranslator();
            started(t, "t2");
            const [r] = t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "t2", status: "failed", _meta: { terminal_output: { terminal_id: "term_1", data: "boom\n" } } }));
            expect(r).toMatchObject({ type: "tool_result", id: "t2", status: "failed" });
            expect(JSON.stringify(r)).toContain("boom");
        });

        it("joins output that arrives in pieces over earlier frames, keeping a chunk that repeats an earlier one", () => {
            const t = new AcpTranslator();
            started(t, "t3");
            t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "t3", status: "in_progress", _meta: { terminal_output: { terminal_id: "term_1", data: "one\n" } } }));
            t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "t3", status: "in_progress", _meta: { terminal_output: { terminal_id: "term_1", data: "two\n" } } }));
            const [piecewise] = t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "t3", status: "completed", content: [{ type: "terminal", terminalId: "term_1" }] }));
            expect(JSON.stringify(piecewise)).toContain("one");
            expect(JSON.stringify(piecewise)).toContain("two");

            started(t, "t4");
            for (const data of ["tick\n", "tick\n"]) {
                t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "t4", status: "in_progress", _meta: { terminal_output: { terminal_id: "term_1", data } } }));
            }
            const [repeated] = t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "t4", status: "completed", _meta: { terminal_output: { terminal_id: "term_1", data: "done\n" } } }));
            expect(JSON.stringify(repeated)).toContain("tick\\ntick\\ndone");
        });

        it("keeps text content as it was, and the terminal's name when no output was sent", () => {
            const t = new AcpTranslator();
            started(t, "t5");
            const [text] = t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "t5", status: "completed", content: [{ type: "content", content: { type: "text", text: "plain" } }] }));
            expect(JSON.stringify(text)).toContain("plain");
            started(t, "t6");
            const [named] = t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "t6", status: "completed", content: [{ type: "terminal", terminalId: "term_1" }] }));
            expect(JSON.stringify(named)).toContain("[terminal term_1]");
        });

        it("ends an open call at the end of the turn with the output it had", () => {
            const t = new AcpTranslator();
            started(t, "t7");
            t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "t7", status: "in_progress", _meta: { terminal_output: { terminal_id: "term_1", data: "partial\n" } } }));
            const ev = t.translate({ jsonrpc: "2.0", id: 9, result: { stopReason: "cancelled" } });
            expect(JSON.stringify(ev)).toContain("partial");
        });
    });

    it("a call reported already complete is started and ended at once", () => {
        const t = new AcpTranslator();
        const ev = t.translate(
            update({ sessionUpdate: "tool_call", toolCallId: "c4", title: "Read file", kind: "read", status: "completed", content: [{ type: "content", content: { type: "text", text: "ok" } }] }),
        );
        expect(ev.map((e) => e.type)).toEqual(["tool_call", "tool_result"]);
    });

    it("ends the turn on the session/prompt response, and ignores other results and updates", () => {
        const t = new AcpTranslator();
        expect(t.translate({ jsonrpc: "2.0", id: 2, result: { stopReason: "end_turn" } })).toEqual([{ type: "session_end", stats: {} }]);
        expect(t.translate({ jsonrpc: "2.0", id: 1, result: { protocolVersion: 1 } })).toEqual([]);
        for (const kind of ["plan", "usage_update", "available_commands_update", "current_mode_update", "user_message_chunk"]) {
            expect(t.translate(update({ sessionUpdate: kind }))).toEqual([]);
        }
    });

    it("a call still open when the turn ends is ended with it (Hermes sends no update for a patch, write_file or read_file call)", () => {
        const t = new AcpTranslator();
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "h1", title: "patch: a.ts", kind: "edit", status: "pending" }));
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "h2", title: "read: b.ts", kind: "read", status: "pending" }));
        t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "h2", status: "completed" }));
        const ev = t.translate({ jsonrpc: "2.0", id: 2, result: { stopReason: "end_turn" } });
        expect(ev.map((e) => e.type)).toEqual(["tool_result", "session_end"]);
        expect(ev[0]).toMatchObject({ type: "tool_result", id: "h1", status: "success" });
        // Ended once: the same turn's end again adds nothing, and a cancelled turn's open call has failed.
        expect(t.translate({ jsonrpc: "2.0", id: 2, result: { stopReason: "end_turn" } }).map((e) => e.type)).toEqual(["session_end"]);
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "h3", title: "patch: c.ts", kind: "edit", status: "pending" }));
        const [cancelled] = t.translate({ jsonrpc: "2.0", id: 3, result: { stopReason: "cancelled" } });
        expect(cancelled).toMatchObject({ type: "tool_result", id: "h3", status: "failed" });
    });

    it("an update that fills in the input or a better title re-emits the same call", () => {
        const t = new AcpTranslator();
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "c6", title: "Read", kind: "read", status: "pending" }));
        // The input arrives later: the same call again, so the parser upgrades it in place.
        const upd = t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "c6", status: "in_progress", rawInput: { path: "a.ts" } }));
        expect(upd).toEqual([{ type: "tool_call", tool: "Read", id: "c6", params: { path: "a.ts" } }]);
        // A better title, keeping the input already known.
        const renamed = t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "c6", title: "Read a.ts" }));
        expect(renamed).toEqual([{ type: "tool_call", tool: "Read a.ts", id: "c6", params: { path: "a.ts" } }]);
        // Nothing new: nothing re-emitted, including the same input repeated.
        expect(t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "c6", status: "in_progress" }))).toEqual([]);
        expect(t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "c6", rawInput: { path: "a.ts" } }))).toEqual([]);
        // The end is named by what was learned.
        const [end] = t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "c6", status: "completed" }));
        expect(end).toMatchObject({ type: "tool_result", id: "c6", status: "success" });
        expect(JSON.stringify(end)).toContain("Read a.ts");
    });

    it("a kind-only update never replaces a real title; it names a call that had none", () => {
        const t = new AcpTranslator();
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "c7", title: "Read a.ts", status: "pending" }));
        expect(t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "c7", kind: "read" }))).toEqual([]);
        const [end] = t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "c7", status: "completed" }));
        expect(JSON.stringify(end)).toContain("Read a.ts");
        // No title at first ("tool"): a kind is better than nothing.
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "c8", status: "pending" }));
        expect(t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "c8", kind: "execute" }))).toEqual([
            { type: "tool_call", tool: "execute", id: "c8", params: {} },
        ]);
    });

    it("a tool call id reused in a later turn ends again", () => {
        const t = new AcpTranslator();
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "call_001", title: "Read", status: "pending" }));
        expect(t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "call_001", status: "completed" }))).toHaveLength(1);
        t.translate({ jsonrpc: "2.0", id: 2, result: { stopReason: "end_turn" } });
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "call_001", title: "Read", status: "pending" }));
        expect(t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "call_001", status: "completed" }))).toHaveLength(1);
        // Even within a turn, a new tool_call frame for an ended id starts over.
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "call_001", title: "Read", status: "pending" }));
        expect(t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "call_001", status: "completed" }))).toHaveLength(1);
    });

    it("reset forgets ended calls", () => {
        const t = new AcpTranslator();
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "c5", title: "x", status: "completed" }));
        t.reset();
        t.translate(update({ sessionUpdate: "tool_call", toolCallId: "c5", title: "x", status: "pending" }));
        expect(t.translate(update({ sessionUpdate: "tool_call_update", toolCallId: "c5", status: "completed" }))).toHaveLength(1);
    });

    it("starts a JSON-RPC error on its own line when text already arrived in the turn", () => {
        const t = new AcpTranslator();
        const chunk = t.translate(update({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Checking the pump." } }));
        expect(chunk).toEqual([{ type: "text", content: "Checking the pump." }]);
        const err = t.translate({ jsonrpc: "2.0", id: 2, error: { code: -32603, message: "429 Too Many Requests" } });
        expect(err).toEqual([{ type: "text", content: "\n\n**Error:** 429 Too Many Requests" }]);
        // After the turn ends, the next turn's error with no preceding text has no leading newlines.
        t.translate({ jsonrpc: "2.0", id: 2, result: { stopReason: "retrying" } });
        const fresh = t.translate({ jsonrpc: "2.0", id: 3, error: { code: -32603, message: "429 Too Many Requests" } });
        expect(fresh).toEqual([{ type: "text", content: "**Error:** 429 Too Many Requests" }]);
    });
});

describe("AcpTranslator — the earlier flat shape still works", () => {
    it("text, thinking, tool call and result", () => {
        const t = new AcpTranslator();
        expect(t.translate({ params: { type: "agent_message_chunk", content: "hi" } })).toEqual([{ type: "text", content: "hi" }]);
        expect(t.translate({ type: "agent_thought_chunk", text: "hm" })).toEqual([{ type: "thinking", content: "hm" }]);
        const [call] = t.translate({ params: { type: "tool_call", toolName: "Read", toolCallId: "t1", input: { p: 1 } } });
        expect(call).toMatchObject({ type: "tool_call", tool: "Read", id: "t1" });
        const [res] = t.translate({ params: { type: "tool_result", toolCallId: "t1", content: "done" } });
        expect(res).toMatchObject({ type: "tool_result", id: "t1", status: "success" });
    });
});

// SPEC_ACP_CLIENT_CONFORMANCE_2026_10_07.md §6: a JSON-RPC error (a refused
// session/new, a failed prompt) is shown, not dropped. It doesn't end the turn
// by itself: it may answer only a steering prompt while the first still runs.
// srv writes a `stopReason: "error"` line after an error that did end it.
describe("AcpTranslator — JSON-RPC errors", () => {
    it("shows the agent's error without ending the turn", () => {
        const t = new AcpTranslator();
        expect(
            t.translate({
                jsonrpc: "2.0",
                id: 2,
                error: { code: -32000, message: "Authentication required: Configure an API key or log in with an OAuth provider." },
            }),
        ).toEqual([
            { type: "text", content: "**Error:** Authentication required: Configure an API key or log in with an OAuth provider. Type `/login` to sign in." },
        ]);
    });

    it("says what to do when DeepSeek Harness has no API key, not where its store and web page are", () => {
        const t = new AcpTranslator();
        expect(
            t.translate({
                jsonrpc: "2.0",
                id: 9,
                error: {
                    code: -32603,
                    message:
                        'Internal error: turn failed: llm-deepseek: no API key for provider route "deepseek-official"; store DEEPSEEK_API_KEY through the credentials service (the web Models page writes it), or export DEEPSEEK_API_KEY in the launching environment',
                },
            }),
        ).toEqual([
            {
                type: "text",
                content:
                    '**DeepSeek needs an API key.** Add the "DeepSeek API key" in the card in this pane (in the AgentMux app, also in [the Vault\'s API keys](agentmux://vault/api-keys)), then send your message again. It is kept in the Vault, never in the agent\'s environment.',
            },
        ]);
    });

    it("adds the error's data when it says more than the message", () => {
        const t = new AcpTranslator();
        const err = (data: unknown, message = "Internal error") =>
            t.translate({ jsonrpc: "2.0", id: 4, error: { code: -32603, message, data } });
        // goose, before a provider is configured.
        expect(err("Failed to resolve provider: Configuration value not found: GOOSE_PROVIDER")).toEqual([
            {
                type: "text",
                content: "**Error:** Internal error: Failed to resolve provider: Configuration value not found: GOOSE_PROVIDER",
            },
        ]);
        // Grok, whose data only repeats what's known; structured data is left out.
        const text = (content: string) => [{ type: "text", content }];
        expect(err("no auth method id provided", "Authentication required")).toEqual(
            text("**Error:** Authentication required: no auth method id provided")
        );
        expect(err("Internal error")).toEqual(text("**Error:** Internal error"));
        expect(err({ details: 1 })).toEqual(text("**Error:** Internal error"));
        // Hermes with no provider configured: the reason is the object's `details`.
        // The pane's "Not signed in" row offers the sign-in, so the transcript does not repeat the harness's raw error.
        expect(err({ details: "No LLM provider configured. Run `hermes model` to select a provider." })).toEqual(
            text("**Not signed in.** This agent has no model provider yet: use Log in below.")
        );
        expect(err({ details: "Internal error" })).toEqual(text("**Error:** Internal error"));
    });

    it("says how to sign in when the agent needs it (ACP's auth_required)", () => {
        const t = new AcpTranslator();
        // As Grok Build 1.0.52 and Cline 3.0.71 answered session/new signed out.
        expect(t.translate({ jsonrpc: "2.0", id: 2, error: { code: -32000, message: "Authentication required", data: "no auth method id provided" } })).toEqual([
            { type: "text", content: "**Error:** Authentication required: no auth method id provided. Type `/login` to sign in." },
        ]);
        expect(t.translate({ jsonrpc: "2.0", id: 2, error: { code: -32000, message: "Authentication required: Call authenticate before starting a session" } })).toEqual([
            { type: "text", content: "**Error:** Authentication required: Call authenticate before starting a session. Type `/login` to sign in." },
        ]);
        expect(t.translate({ jsonrpc: "2.0", id: 2, error: { code: -32000, message: "Not logged in" } })).toEqual([
            { type: "text", content: "**Error:** Not logged in. Type `/login` to sign in." },
        ]);
        expect(t.translate({ jsonrpc: "2.0", id: 2, error: { code: -32000, message: "OAuth session expired" } })).toEqual([
            { type: "text", content: "**Error:** OAuth session expired. Type `/login` to sign in." },
        ]);
        expect(t.translate({ jsonrpc: "2.0", id: 2, error: { code: -32000, message: "Request failed", data: { http_status: 401 } } })).toEqual([
            { type: "text", content: "**Error:** Request failed. Type `/login` to sign in." },
        ]);
    });

    it("omits the /login hint on -32000 errors that are not about sign-in", () => {
        const t = new AcpTranslator();
        expect(t.translate({ jsonrpc: "2.0", id: 2, error: { code: -32000, message: "stand-in refuses this." } })).toEqual([
            { type: "text", content: "**Error:** stand-in refuses this." },
        ]);
        expect(t.translate({ jsonrpc: "2.0", id: 2, error: { code: -32000, message: "request failed", data: { status: 402 } } })).toEqual([
            { type: "text", content: "**Error:** request failed" },
        ]);
        expect(t.translate({ jsonrpc: "2.0", id: 2, error: { code: -32000, message: "Individual quota reached. Unauthorized." } })).toEqual([
            { type: "text", content: "**Error:** Individual quota reached. Unauthorized." },
        ]);
        expect(t.translate({ jsonrpc: "2.0", id: 2, error: { code: -32000, message: "Proxy authentication required" } })).toEqual([
            { type: "text", content: "**Error:** Proxy authentication required" },
        ]);
    });

    it("still says something for an error with no message", () => {
        const t = new AcpTranslator();
        expect(t.translate({ jsonrpc: "2.0", id: 3, error: { code: -32603 } })).toEqual([
            { type: "text", content: "**Error:** the agent returned an error" },
        ]);
    });

    it("ends the turn as failed on srv's turn-end line after an error", () => {
        const t = new AcpTranslator();
        expect(t.translate({ jsonrpc: "2.0", result: { stopReason: "error" } })).toEqual([
            { type: "session_end", stats: {}, failed: true },
        ]);
    });

    it("closes open tool calls and separates the error text from the next reply on attempt_error without ending the turn", async () => {
        const t = new AcpTranslator();
        const parser = new ClaudeCodeStreamParser();
        const feed = async (raw: unknown) => {
            const events = t.translate(raw);
            const nodes = [];
            for (const ev of events) {
                nodes.push(...(await parser.parseEvent(ev)));
            }
            return { events, nodes };
        };

        // Open tool call from the failed attempt.
        await feed({
            jsonrpc: "2.0",
            method: "session/update",
            params: { sessionId: "s", update: { sessionUpdate: "tool_call", toolCallId: "c1", title: "Read", kind: "read", rawInput: {} } },
        });
        // Error text from the failed attempt.
        const err = await feed({
            jsonrpc: "2.0",
            id: 1,
            error: { code: -32603, message: "429 Too Many Requests" },
        });
        expect(err.nodes).toHaveLength(1);
        expect(err.nodes[0]).toMatchObject({ type: "markdown", content: "**Error:** 429 Too Many Requests" });

        // srv's attempt_error marker: ends open tool calls as failed and closes the text run, with no session_end.
        const marker = await feed({ jsonrpc: "2.0", result: { stopReason: "attempt_error" } });
        expect(marker.events.some((e) => e.type === "session_end")).toBe(false);
        expect(marker.events).toEqual([
            expect.objectContaining({ type: "tool_result", id: "c1", status: "failed" }),
            { type: "attempt_end" },
        ]);

        // Next reply (from retry or queued prompt) must start a fresh markdown node, not append to the error text.
        const reply = await feed({
            jsonrpc: "2.0",
            method: "session/update",
            params: { sessionId: "s", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "done" } } },
        });
        expect(reply.nodes).toHaveLength(1);
        expect(reply.nodes[0]).toMatchObject({ type: "markdown", content: "done" });
        expect(reply.nodes[0].id).not.toBe(err.nodes[0].id);
    });
});

// Prompt responses as OpenCode 1.19.0 sent them (measured 2026-10-14).
describe("AcpTranslator — the turn's usage, for an agent measured to report it", () => {
    const end = (usage: unknown) => ({ jsonrpc: "2.0", id: 4, result: { stopReason: "end_turn", usage } });

    it("is left out unless the agent's format reads it", () => {
        const t = new AcpTranslator();
        expect(t.translate(end({ inputTokens: 463, outputTokens: 3, cachedReadTokens: 15232 }))).toEqual([{ type: "session_end", stats: {} }]);
    });

    it("reads the input as the uncached share beside the cache, and adds thought tokens to the output", () => {
        const t = new AcpTranslator({ readsPromptUsage: true });
        const usage = { inputTokens: 13511, outputTokens: 2, totalTokens: 15344, thoughtTokens: 39, cachedReadTokens: 1792 };
        expect(t.translate(end(usage))).toEqual([
            {
                type: "session_end",
                stats: {
                    input_tokens: 15303,
                    fresh_input_tokens: 13511,
                    cache_creation_input_tokens: 0,
                    cache_read_input_tokens: 1792,
                    output_tokens: 41,
                },
            },
        ]);
    });

    it("keeps the breakdown summing to the input when the cache is written", () => {
        const t = new AcpTranslator({ readsPromptUsage: true });
        const [ev] = t.translate(end({ inputTokens: 100, outputTokens: 5, cachedReadTokens: 900, cachedWriteTokens: 200 }));
        if (ev?.type !== "session_end") throw new Error("expected session_end");
        const { input_tokens, fresh_input_tokens, cache_creation_input_tokens, cache_read_input_tokens } = ev.stats;
        expect(input_tokens).toBe(1200);
        expect((fresh_input_tokens ?? 0) + (cache_creation_input_tokens ?? 0) + (cache_read_input_tokens ?? 0)).toBe(input_tokens);
    });

    it("ends the turn with no stats for missing, null or malformed usage", () => {
        for (const usage of [undefined, null, "lots", { inputTokens: "13511", outputTokens: -2 }]) {
            const t = new AcpTranslator({ readsPromptUsage: true });
            expect(t.translate(end(usage))).toEqual([{ type: "session_end", stats: {} }]);
        }
    });

    it("is read for OpenCode, live and in history, and for no other ACP agent", () => {
        expect(PROVIDERS.opencode.styledOutputFormat).toBe("opencode-acp");
        const usage = { inputTokens: 463, outputTokens: 3, cachedReadTokens: 15232 };
        for (const t of [createTranslator("opencode-acp"), createTranslator("opencode-acp", { replay: true })]) {
            expect(t.translate(end(usage))).toEqual([
                { type: "session_end", stats: { input_tokens: 15695, fresh_input_tokens: 463, cache_creation_input_tokens: 0, cache_read_input_tokens: 15232, output_tokens: 3 } },
            ]);
        }
        expect(createTranslator("acp").translate(end(usage))).toEqual([{ type: "session_end", stats: {} }]);
    });
});

describe("AcpTranslator — the user record srv writes", () => {
    const record = { type: "user", message: { role: "user", content: "check the build" }, amx: { v: 1, verified: true, origin: { kind: "agent", from: "agent1" } } };

    it("renders it on replay with its verified origin, and not live (the pane already shows what it typed)", () => {
        expect(new AcpTranslator({ replay: true }).translate(record)).toEqual([
            { type: "user_message", message: "check the build", origin: { kind: "agent", from: "agent1" } },
        ]);
        expect(new AcpTranslator().translate(record)).toEqual([]);
    });
});
