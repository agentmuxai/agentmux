// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A service call, a WebSocket RPC, another WebSocket command, or a stray HTTP fetch. */
export type CommandKind = "service" | "rpc" | "ws" | "http";

const WRITE_START =
    /^(create|update|delete|set|save|close|quit|shutdown|focus|send|add|remove|move|rename|write|ack|dismiss|telemetry|put|post|issue|kill|cancel|clear|hide|pin|unpin|register|unregister|subscribe|unsubscribe)/i;

const READ_START = /^(get|list|read|fetch|load|check|probe|search|count)/i;

/** `read` or `write` from the call's name. A dotted name uses its last part (`object.GetObject` → `GetObject`). */
export function commandOp(kind: CommandKind, name: string): "read" | "write" {
    if (kind === "http") return "read";
    const leaf = name.split(".").pop() ?? name;
    if (READ_START.test(leaf)) return "read";
    if (WRITE_START.test(leaf)) return "write";
    // A service or a raw socket command we cannot name is a write. An RPC we cannot name is a read.
    return kind === "rpc" ? "read" : "write";
}

/** The empty value of a list-shaped read. Everything else is null. */
export function emptyRead(method: string): unknown {
    if (/List|All|Ids/.test(method) || /s$/i.test(method)) return [];
    return null;
}
