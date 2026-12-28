// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { SessionStats, StreamEvent } from "../../../agent-model/types";
import { LIMIT_WORDS } from "../failure/sign-in-error";
import { replayedUserMessage, type OutputTranslator } from "./translator";
import { ToolCorrelator, wrapOutput } from "./tool-correlation";

/**
 * Universal translator for agents speaking the Agent Client Protocol (ACP).
 *
 * ACP is JSON-RPC 2.0 over stdio, and srv writes each line to the transcript as
 * it came (blockcontroller/acp.rs). Streaming arrives as `session/update`
 * notifications whose kind is `params.update.sessionUpdate`
 * (https://agentclientprotocol.com/protocol/prompt-turn):
 *
 *   agent_message_chunk  — `content` is a ContentBlock (`{type: "text", text}`)
 *   agent_thought_chunk  — reasoning, same shape
 *   tool_call            — `toolCallId`, `title`, `kind`, `status`, `rawInput`, …
 *   tool_call_update     — the same call later: may fill in `rawInput`, `title`
 *                          or `kind` (re-emitted as the same call, which the
 *                          parser upgrades in place); `completed` / `failed`
 *                          ends it, with `content` (text, diff, terminal)
 *                          and/or `rawOutput`
 *   plan, usage_update, available_commands_update, current_mode_update,
 *   user_message_chunk   — not rendered
 *
 * The turn ends with the `session/prompt` response's `result.stopReason`. Its
 * `usage` is read only with `readsPromptUsage`: ACP leaves open whether it is
 * per-turn or cumulative and whether `inputTokens` includes the cache
 * (agent-client-protocol#1860), so it is turned on per agent once measured.
 *
 * The first version read a flat `params.type` (`agent_message_chunk`,
 * `tool_call`, `tool_result` with `content`/`toolName`/`input`), which no ACP
 * agent sends, so a spec-compliant agent's pane stayed empty. That shape is
 * still accepted, in case some agent emits it.
 */
export class AcpTranslator implements OutputTranslator {
    // Correlates tool call IDs to tool names for result resolution.
    private tools = new ToolCorrelator();
    // Tool calls already ended, so a repeated `completed` update (or one after
    // a `tool_call` that arrived already complete) doesn't end it twice.
    private ended = new Set<string>();
    // Each open call's name and input as known so far: an update may carry
    // the input (often empty at first) or a better title later.
    // `named`: the name came from the call's own `name`/`title`, not its `kind`.
    private calls = new Map<string, { name: string; named: boolean; input: Record<string, any> }>();
    /** A call's terminal output so far, from `_meta.terminal_output` on its frames (an agent that streams a command's output). */
    private terminal = new Map<string, string>();
    /** Whether this turn has emitted message text since the last error or turn end, so a JSON-RPC error starts on its own line. */
    private hasMessageText = false;

    constructor(private readonly opts: { readsPromptUsage?: boolean; replay?: boolean } = {}) {}

    translate(rawEvent: any): StreamEvent[] {
        if (!rawEvent || typeof rawEvent !== "object") return [];

        // The user message srv records after it delivers a prompt (ACP agents echo none): a
        // `{"type":"user"}` record with the signed origin, rendered like the five CLIs' records.
        const user = replayedUserMessage(rawEvent, this.opts.replay);
        if (user) return user;

        // The `session/prompt` response: the turn is over, and with it every
        // call it made (an agent may reuse ids such as `call_001` next turn).
        const stopReason = rawEvent.result?.stopReason;
        if (typeof stopReason === "string") {
            // A call the agent never reported finished is over with the turn: Hermes 0.19.0 sends the end of a patch,
            // write_file or read_file call in a step callback that fails on the call's arguments (a JSON string where
            // it reads a dict), so those rows would stay on "Thinking…" for good. Ended here, with no output.
            const ended = this.endOpenCalls(stopReason === "end_turn" || stopReason === "max_tokens" ? "success" : "failed");
            this.ended.clear();
            this.calls.clear();
            this.terminal.clear();
            this.hasMessageText = false;
            if (stopReason === "retrying" || stopReason === "notice") {
                return [...ended, { type: "attempt_end", settleIdle: true }];
            }
            if (stopReason === "attempt_error") {
                return [...ended, { type: "attempt_end" }];
            }
            const stats = this.opts.readsPromptUsage ? promptUsageStats(rawEvent.result.usage) : {};
            return [...ended, { type: "session_end", stats, ...(stopReason === "error" ? { failed: true } : {}) }];
        }

        // A JSON-RPC error: a failed prompt, or a session the agent refused to
        // open (pi's "Authentication required"). Shown; it does not end the
        // turn by itself, since it may answer only a steering prompt while the
        // first still runs. srv writes a `stopReason` after an error that did
        // end the turn (TURN_ENDED_BY_ERROR in blockcontroller/acp.rs).
        const error = rawEvent.error;
        if (error && typeof error === "object" && rawEvent.id != null) {
            const message = typeof error.message === "string" && error.message ? error.message : "the agent returned an error";
            // JSON-RPC's `data` often holds the reason a generic message hides:
            // goose answers "Internal error" with "Failed to resolve provider:
            // … GOOSE_PROVIDER" in `data`; Hermes answers "Internal error" with
            // `data: { details: "No LLM provider configured. Run `hermes model` …" }`.
            const raw = typeof error.data === "string" ? error.data : error.data?.details;
            const data = typeof raw === "string" ? raw.trim() : "";
            const detail = data && !message.includes(data) ? `: ${data}` : "";
            // ACP's auth_required (-32000), as Grok Build and Cline send it
            // signed out: the agent's own sign-in, which `/login` runs.
            const said = `${message}${detail}`;
            const lead = this.hasMessageText ? "\n\n" : "";
            this.hasMessageText = false;
            // DeepSeek Harness has no key: its own words name an internal store and a `dsh web` page the pane cannot
            // reach. srv files a Vault request for the key in this pane, so say what the person can do here.
            const noKey = deepseekNoKey(said);
            if (noKey) return [{ type: "text", content: `${lead}${noKey}` }];
            // Hermes before its first sign-in: srv shows the "Not signed in" row for it (failure_rules.rs `no_model_provider`).
            if (/no llm provider configured/i.test(said)) return [{ type: "text", content: `${lead}${NO_PROVIDER_TEXT}` }];
            const hint = isAcpSignInError(error.code, said, error.data) ? `${/[.!?]$/.test(said) ? "" : "."} Type \`/login\` to sign in.` : "";
            return [{ type: "text", content: `${lead}**Error:** ${said}${hint}` }];
        }

        // The raw event may be the full JSON-RPC envelope or just the params.
        const params = rawEvent.params ?? rawEvent;
        const update = params?.update;
        if (update && typeof update === "object" && typeof update.sessionUpdate === "string") {
            return this.translateUpdate(update);
        }
        return this.translateFlat(params);
    }

    /** A standard `session/update`. */
    private translateUpdate(u: any): StreamEvent[] {
        switch (u.sessionUpdate) {
            case "agent_message_chunk": {
                const content = blockText(u.content);
                if (!content) return [];
                this.hasMessageText = true;
                return [{ type: "text", content }];
            }
            case "agent_thought_chunk": {
                const content = blockText(u.content);
                return content ? [{ type: "thinking", content }] : [];
            }
            case "tool_call": {
                const toolId = typeof u.toolCallId === "string" && u.toolCallId ? u.toolCallId : `tool-${Date.now()}`;
                const call = { name: toolName(u), named: givenName(u) != null, input: toolInput(u) };
                this.calls.set(toolId, call);
                // A new call frame starts a fresh lifecycle for its id.
                this.ended.delete(toolId);
                this.terminal.delete(toolId);
                this.noteTerminal(toolId, u);
                const events: StreamEvent[] = [this.tools.call(call.name, toolId, call.input)];
                // An agent may report a call that has already finished.
                const end = this.endIfDone(toolId, u);
                if (end) events.push(end);
                return events;
            }
            case "tool_call_update": {
                const toolId = typeof u.toolCallId === "string" ? u.toolCallId : "";
                if (!toolId) return [];
                this.noteTerminal(toolId, u);
                const events: StreamEvent[] = [];
                // New input or a new name: the same call again, upgraded in place.
                const known = this.calls.get(toolId);
                if (known && !this.ended.has(toolId)) {
                    // A real name or title wins; a bare `kind` ("read") only
                    // stands in while the call has no real name yet.
                    const given = givenName(u);
                    const kind = typeof u.kind === "string" && u.kind ? u.kind : null;
                    const name = given ?? (!known.named && kind ? kind : known.name);
                    const named = known.named || given != null;
                    const input = Object.keys(toolInput(u)).length > 0 ? toolInput(u) : known.input;
                    // By content: each frame parses to a fresh object.
                    if (name !== known.name || JSON.stringify(input) !== JSON.stringify(known.input)) {
                        const call = { name, named, input };
                        this.calls.set(toolId, call);
                        events.push(this.tools.call(call.name, toolId, call.input));
                    }
                }
                const end = this.endIfDone(toolId, u);
                if (end) events.push(end);
                return events;
            }
            default:
                return [];
        }
    }

    /** A result with no output for every call still open, `success` when the turn ended as the agent meant it to. */
    private endOpenCalls(status: "success" | "failed"): StreamEvent[] {
        const events: StreamEvent[] = [];
        for (const [toolId, call] of this.calls) {
            if (this.ended.has(toolId)) continue;
            this.ended.add(toolId);
            events.push(this.tools.result(toolId, status, wrapOutput(this.terminal.get(toolId) ?? ""), call.name));
            this.terminal.delete(toolId);
        }
        return events;
    }

    /** The tool result for a call whose status is `completed` or `failed`. */
    private endIfDone(toolId: string, u: any): StreamEvent | null {
        if (u.status !== "completed" && u.status !== "failed") return null;
        if (this.ended.has(toolId)) return null;
        this.ended.add(toolId);
        const name = this.calls.get(toolId)?.name ?? toolName(u);
        this.calls.delete(toolId);
        const output = toolOutput(u, this.terminal.get(toolId) ?? "");
        this.terminal.delete(toolId);
        return this.tools.result(toolId, u.status === "failed" ? "failed" : "success", wrapOutput(output), name);
    }

    /** Keeps what a frame's `_meta.terminal_output` says of the call's output. */
    private noteTerminal(toolId: string, u: any): void {
        if (this.ended.has(toolId)) return;
        const data = terminalData(u);
        if (!data) return;
        // `data` is what the terminal wrote since the last frame (the ACP terminal extension streams chunks): appended as it comes,
        // so two identical chunks stay two.
        this.terminal.set(toolId, (this.terminal.get(toolId) ?? "") + data);
    }

    /** The flat shape the first version expected (`params.type`). */
    private translateFlat(params: any): StreamEvent[] {
        const type: string = params?.type ?? "";
        switch (type) {
            case "agent_message_chunk": {
                const content: string = params.content ?? params.text ?? "";
                if (!content) return [];
                this.hasMessageText = true;
                return [{ type: "text", content }];
            }
            case "agent_thought_chunk": {
                const content: string = params.content ?? params.text ?? "";
                return content ? [{ type: "thinking", content }] : [];
            }
            case "tool_call": {
                const name: string = params.toolName ?? params.name ?? "unknown";
                const toolId: string = params.toolCallId ?? params.id ?? `tool-${Date.now()}`;
                const toolParams: Record<string, any> = params.input ?? params.parameters ?? {};
                return [this.tools.call(name, toolId, toolParams)];
            }
            case "tool_result": {
                const toolId: string = params.toolCallId ?? params.id ?? "";
                const isError = params.isError === true || params.status === "error";
                const output = params.content ?? params.output ?? "";
                return [this.tools.result(toolId, isError ? "failed" : "success", wrapOutput(output), params.toolName ?? "unknown")];
            }
            default:
                // Lifecycle traffic (initialize, session/new results, …).
                return [];
        }
    }

    reset(): void {
        this.tools.reset();
        this.ended.clear();
        this.calls.clear();
        this.terminal.clear();
        this.hasMessageText = false;
    }
}

/**
 * A prompt response's `usage` as the turn's stats, for an agent measured to
 * report it the way OpenCode 1.19 does: the turn's last model call, with
 * `inputTokens` the uncached share beside `cachedReadTokens` and
 * `cachedWriteTokens` (their sum is that call's whole prompt, `usage_update`'s
 * `used`). Output is that call's too, plus its `thoughtTokens`.
 */
function promptUsageStats(usage: any): SessionStats {
    if (!usage || typeof usage !== "object") return {};
    const count = (v: unknown) => (typeof v === "number" && Number.isFinite(v) && v > 0 ? v : 0);
    const fresh = count(usage.inputTokens);
    const cacheRead = count(usage.cachedReadTokens);
    const cacheCreation = count(usage.cachedWriteTokens);
    const output = count(usage.outputTokens) + count(usage.thoughtTokens);
    const stats: SessionStats = {};
    const input = fresh + cacheRead + cacheCreation;
    if (input > 0) {
        stats.input_tokens = input;
        stats.fresh_input_tokens = fresh;
        stats.cache_creation_input_tokens = cacheCreation;
        stats.cache_read_input_tokens = cacheRead;
    }
    if (output > 0) stats.output_tokens = output;
    return stats;
}

/**
 * What the pane says in place of a harness error that it has no API key, for DeepSeek Harness only (`dsh`): its own
 * message names its credential store and a `dsh web` page, neither of which the person can reach from here, while
 * srv has filed a Vault request for the key whose card is in this pane (in the browser host, where the Vault is
 * desktop-only, the Vault's own API keys place is linked so the key still has somewhere to go). The words of the link
 * avoid a place path, which the deep-link ratchet counts in code. `null` for any other error.
 */
function deepseekNoKey(said: string): string | null {
    if (!/llm-deepseek: no API key for provider route/.test(said)) return null;
    return '**DeepSeek needs an API key.** Add the "DeepSeek API key" in the card in this pane (in the AgentMux app, also in [the Vault\'s API keys](agentmux://vault/api-keys)), then send your message again. It is kept in the Vault, never in the agent\'s environment.';
}

/** What the transcript says for a harness with no model provider yet (the row below it offers the sign-in). */
const NO_PROVIDER_TEXT = "**Not signed in.** This agent has no model provider yet: use Log in below.";

/** The text of a ContentBlock (`{type: "text", text}`); "" for anything else. */
function blockText(block: any): string {
    if (typeof block === "string") return block;
    if (block && typeof block === "object" && block.type === "text" && typeof block.text === "string") return block.text;
    return "";
}

/** A tool call's own `name` or `title`, if it carries one. */
function givenName(u: any): string | null {
    for (const v of [u.name, u.title]) {
        if (typeof v === "string" && v) return v;
    }
    return null;
}

/** A tool call's display name: its `name`, else its `title`, else its `kind`. */
function toolName(u: any): string {
    for (const v of [u.name, u.title, u.kind]) {
        if (typeof v === "string" && v) return v;
    }
    return "tool";
}

/** A tool call's input: `rawInput` when it is an object. */
function toolInput(u: any): Record<string, any> {
    return u.rawInput && typeof u.rawInput === "object" && !Array.isArray(u.rawInput) ? u.rawInput : {};
}

/**
 * The command output an agent reports in a frame's `_meta.terminal_output` (`{ terminal_id, data }`, the ACP terminal
 * extension: Pi and Hermes send a command's output there, with a `terminal` content item that names only the terminal).
 */
function terminalData(u: any): string {
    const t = u?._meta?.terminal_output;
    const data = typeof t === "string" ? t : t?.data;
    return typeof data === "string" ? data : "";
}

/**
 * A finished tool call's output, as text: its `content` items (text blocks,
 * diffs as `path` plus the new text, terminals as the command's output when the
 * agent sent it, else by id), else `rawOutput`. `streamed` is the terminal
 * output the call's frames carried (this one included).
 */
function toolOutput(u: any, streamed = ""): string {
    const parts: string[] = [];
    if (Array.isArray(u.content)) {
        for (const item of u.content) {
            if (!item || typeof item !== "object") continue;
            if (item.type === "content") {
                const t = blockText(item.content);
                if (t) parts.push(t);
            } else if (item.type === "diff" && typeof item.path === "string") {
                parts.push(`${item.path}\n${typeof item.newText === "string" ? item.newText : ""}`);
            } else if (item.type === "terminal") {
                if (streamed) {
                    parts.push(streamed);
                    streamed = "";
                } else if (typeof item.terminalId === "string") {
                    parts.push(`[terminal ${item.terminalId}]`);
                }
            }
        }
    }
    // Output with no content item to carry it: the call's own frames still said it.
    if (streamed) parts.push(streamed);
    if (parts.length > 0) return parts.join("\n");
    if (u.rawOutput == null) return "";
    return typeof u.rawOutput === "string" ? u.rawOutput : JSON.stringify(u.rawOutput, null, 2);
}

const ACP_SIGN_IN_WORDS = /authentication required|authentication_error|authentication_failed|authentication failed|invalid authentication|failed to authenticate|unauthenticated|not authenticated|not logged in|not signed in|login required|sign in required|please run \/login|invalid api key|invalid x-api-key|oauth session expired|unauthorized|\b(?:http|status)\s*401\b/i;

/**
 * Whether a JSON-RPC error is a sign-in failure that `/login` answers. JSON-RPC `-32000` is the generic
 * implementation-defined server-error code as well as ACP's `auth_required`, so the code alone is not
 * enough: the text (or an HTTP 401 status in `data`) must name an auth/sign-in problem and not a quota,
 * proxy, or plan-feature refusal.
 */
function isAcpSignInError(code: unknown, said: string, data: unknown): boolean {
    if (code !== -32000) return false;
    if (LIMIT_WORDS.test(said)) return false;
    if (/proxy authentication required/i.test(said)) return false;
    if (/not authorized to use this copilot feature/i.test(said)) return false;
    const status = typeof data === "object" && data != null
        ? ((data as { http_status?: unknown; status?: unknown }).http_status ?? (data as { status?: unknown }).status)
        : undefined;
    if (status === 401) return true;
    return ACP_SIGN_IN_WORDS.test(said);
}
