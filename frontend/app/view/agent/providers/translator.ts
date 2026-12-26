// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { MessageOrigin } from "@/types/rpc/MessageOrigin";
import type { PermissionRequestEvent, StreamEvent } from "../../../agent-model/types";

/**
 * Translates raw CLI output events into the internal StreamEvent format.
 * Each provider has its own translator implementation.
 */
export interface OutputTranslator {
    /**
     * Translate a raw event object (parsed from JSON) into zero or more StreamEvents.
     * Returns empty array if the event should be discarded (e.g., metadata events).
     */
    translate(rawEvent: any): StreamEvent[];

    /**
     * Reset any internal state (e.g., between sessions).
     */
    reset(): void;

    /**
     * Detect a per-tool-call permission request in the CLI's output and
     * synthesise a `PermissionRequestEvent`. Returns null if the input
     * isn't a permission gate. Today every implementation returns null
     * — the type hook lands in v1 PR-1; the actual detection arrives
     * per-provider in later PRs.
     *
     * `raw` is whatever shape the provider's stdout produced — a
     * stream-json event, a parsed Anthropic message, or a raw text
     * line for CLIs that prompt on tty. The translator decides.
     *
     * Spec: docs/specs/SPEC_DECISION_PROMPT_2026_04_24.md §9.
     */
    parsePermissionRequest?(raw: unknown): PermissionRequestEvent | null;
}

/**
 * The paired device a stored user record says sent it: srv adds
 * `"amx":{"via":"viewer","device":…,"message_id":…}` beside a message the
 * user sent from their phone (`crates/srv-core/src/backend/viewer/origin.rs`).
 * Undefined for every other record.
 */
export function deviceOrigin(rawEvent: unknown): string | undefined {
    const amx = (rawEvent as { amx?: { via?: unknown; device?: unknown } } | null)?.amx;
    if (amx?.via !== "viewer" || typeof amx.device !== "string" || !amx.device) return undefined;
    return amx.device;
}

const ORIGIN_KINDS = new Set(["user", "broadcast", "agent", "service", "schedule", "task", "supervisor", "system"]);

/**
 * The origin a stored user record carries, only when srv signed it and the signature held:
 * srv replaces `amx` on every read, keeping `verified: true` and the signed parts for a record whose
 * signature checks out and removing it otherwise. A record with an `amx` of its own, an unknown
 * `amx.v`, an unknown `kind` or a malformed origin is untyped, the same as one with none, and is
 * shown in the container (SPEC_MESSAGE_ORIGIN_AND_ONE_CONTAINER_2026_10_25.md §6.1, §7).
 */
export function recordOrigin(rawEvent: unknown): { origin: MessageOrigin; notes: string[] } | undefined {
    const amx = (rawEvent as { amx?: Record<string, unknown> } | null)?.amx;
    if (!amx || typeof amx !== "object" || amx.verified !== true || amx.v !== 1) return undefined;
    const origin = amx.origin as MessageOrigin | undefined;
    if (!origin || typeof origin !== "object" || !ORIGIN_KINDS.has(origin.kind)) return undefined;
    const notes = Array.isArray(amx.notes) ? amx.notes.filter((n): n is string => typeof n === "string") : [];
    return { origin, notes };
}

/**
 * Whether srv says a container agent wrote the words of the stored record `rawEvent` (`amx.writer.runtime`): a line
 * a container wrote and srv stamped, a line in a fork's copied history that may be a container's, or a message
 * a container agent sent. It only ever says "container": no other value makes a record looser than its pane, so a
 * record that claims anything else, or carries a malformed `amx`, reads as not marked.
 */
export function writtenInContainer(rawEvent: unknown): boolean {
    const runtime = (rawEvent as { amx?: { writer?: { runtime?: unknown } } } | null)?.amx?.writer?.runtime;
    return typeof runtime === "string" && WRITER_RUNTIMES_THAT_CONFINE.has(runtime);
}

/** The writer stamps srv writes (`amx.writer.runtime`) that confine a row; not an agent's mode, which `runtime-kind.ts` answers. */
const WRITER_RUNTIMES_THAT_CONFINE: ReadonlySet<string> = new Set(["container"]);

/**
 * `rawEvent`, a record taken from a live line, as a read would show it. srv announces a line before any read has
 * marked it `verified`, and takes every `amx` it did not sign out of it first (`drop_unsigned_amx`), so a signature
 * on an announced line is srv's own.
 */
export function announced(rawEvent: unknown): unknown {
    const record = rawEvent as { amx?: { sig?: unknown } } | null;
    return typeof record?.amx?.sig === "string" ? { ...record, amx: { ...record.amx, verified: true } } : rawEvent;
}

/**
 * The origin fields of a `user_message` event for the stored record `rawEvent`. `recorded`: the
 * provider is one srv writes the user record for (the CLIs, ACP and the Codex App Server), so a
 * record with no verified origin is untyped; for Gemini, whose CLI echoes the prompt, a record that has
 * none keeps today's reading.
 */
export function originFields(
    rawEvent: unknown,
    recorded: boolean
): { origin?: MessageOrigin; notes?: string[]; untyped?: true } {
    const found = recordOrigin(rawEvent);
    if (found) return found.notes.length ? found : { origin: found.origin };
    return recorded ? { untyped: true } : {};
}

/**
 * Whether a stored user record says no pane typed it: srv adds
 * `"amx":{"via":"inject"}` to a message that came from elsewhere (a jekt, a
 * broadcast, a schedule) for a CLI that doesn't echo its prompt, and publishes
 * it as a plain record (`persist_injected_user_line`).
 */
export function isInjected(rawEvent: unknown): boolean {
    return (rawEvent as { amx?: { via?: unknown } } | null)?.amx?.via === "inject";
}

/**
 * The user's message as the backend writes it into the transcript for CLIs
 * that don't echo their prompt (Claude's stdin line; for Codex and Kimi, the
 * per-turn subprocess controller's `UserRecordSink`): a
 * `{"type":"user","message":{"content":"…"}}` record. On replay it becomes the
 * user_message node. Live, the pane already shows the message optimistically
 * and the transcript cursor hands the record to its echo ledger, so a live
 * translator must not render it again — hence replay-only, as Gemini's echo.
 * A message no pane typed is the exception, so it renders live too: one sent
 * from a paired device, and one injected by a jekt, broadcast or schedule
 * (`isInjected`). Returns null when the record isn't one.
 */
export function replayedUserMessage(rawEvent: unknown, replay: boolean | undefined): StreamEvent[] | null {
    const rec = rawEvent as { type?: unknown; message?: { content?: unknown } } | null;
    if (rec?.type !== "user") return null;
    const content = rec.message?.content;
    const fromDevice = deviceOrigin(rawEvent);
    const injectedLive = !replay && !fromDevice && isInjected(rawEvent);
    if ((!replay && !fromDevice && !injectedLive) || typeof content !== "string" || !content) return [];
    return [
        {
            type: "user_message",
            message: content,
            // Live, "just now" as the Claude translator stamps a user message.
            ...(injectedLive ? { timestamp: Date.now() } : {}),
            ...(fromDevice ? { fromDevice } : {}),
            ...originFields(rawEvent, true),
        },
    ];
}
