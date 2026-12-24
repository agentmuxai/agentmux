// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What this window's panes have told a language server is open. One server serves every pane of a project, so a file
 * shown in two panes is one document: opened once, versioned once, and closed when the last pane lets go of it.
 */

import type { LspPublishDiagnosticsParams } from "./lsp-types";

export interface OpenDoc {
    holders: Set<object>;
    version: number;
    /** The text the server was last given. */
    text: string;
    /** What the server last said about it, for a pane that joins. */
    diagnostics: LspPublishDiagnosticsParams | null;
}

const docs = new Map<string, OpenDoc>();
const keyOf = (serverId: string, uri: string) => `${serverId}\n${uri}`;

export function openDoc(serverId: string | null, uri: string | null): OpenDoc | undefined {
    return serverId && uri ? docs.get(keyOf(serverId, uri)) : undefined;
}

/** `holder` shows the file. `opened` when no pane held it, so the server has to be told. */
export function holdDoc(serverId: string, uri: string, holder: object, text: string): { doc: OpenDoc; opened: boolean } {
    const held = openDoc(serverId, uri);
    if (held) {
        held.holders.add(holder);
        return { doc: held, opened: false };
    }
    const doc: OpenDoc = { holders: new Set([holder]), version: 1, text, diagnostics: null };
    docs.set(keyOf(serverId, uri), doc);
    return { doc, opened: true };
}

/** `holder` lets go. True when no pane holds the file any more, so the server may be told it is closed. */
export function releaseDoc(serverId: string, uri: string, holder: object): boolean {
    const doc = openDoc(serverId, uri);
    if (!doc) return true;
    doc.holders.delete(holder);
    if (doc.holders.size > 0) return false;
    docs.delete(keyOf(serverId, uri));
    return true;
}

/** `holder` is no longer served: it holds nothing. */
export function releaseAll(holder: object): void {
    for (const [key, doc] of docs) {
        doc.holders.delete(holder);
        if (doc.holders.size === 0) docs.delete(key);
    }
}
