// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which codes of an authenticator's export have been read. An export of many accounts is cut into several QR codes
// (`otpauth-migration://offline?data=...`), each a protobuf batch that says how many codes the export has (`batch_size`),
// which one this is (`batch_index`) and which export it belongs to (`batch_id`). Only those three numbers are read here:
// the keys are read by srv, and the page keeps none of them.

const PREFIX = "otpauth-migration://";
/** An export that claims more codes than this is not read: it is not an authenticator's (a code holds a handful of accounts). */
const MOST_EXPORT_CODES = 100;

/** The export a code belongs to, and which of its codes were read. */
export type ExportProgress = {
    /** How many codes the export has. */
    size: number;
    /** The numbers (from 1) of the codes read. */
    have: number[];
    /** The numbers (from 1) of the codes not read. */
    missing: number[];
};

type Header = { id: number; size: number; index: number };

/** The bytes of the batch a code carries, or none when the text is not an export link. */
function payloadOf(text: string): Uint8Array | null {
    const trimmed = text.trim();
    if (!trimmed.toLowerCase().startsWith(PREFIX)) return null;
    const query = trimmed.slice(trimmed.indexOf("?") + 1);
    const raw = query.split("&").find((p) => p.startsWith("data="))?.slice(5);
    if (!raw) return null;
    try {
        const base64 = decodeURIComponent(raw).replace(/ /g, "+").replace(/-/g, "+").replace(/_/g, "/");
        const binary = atob(base64.padEnd(Math.ceil(base64.length / 4) * 4, "="));
        return Uint8Array.from(binary, (c) => c.charCodeAt(0));
    } catch {
        return null;
    }
}

/**
 * The varint at `at`, and where it ends; null when it runs off the end or is longer than 10 bytes. Only the low 32 bits are
 * kept: that is all a batch's numbers need, and `batch_id` is an int32, which protobuf writes as 10 bytes when it is
 * negative (as an authenticator's export often has it).
 */
function varint(bytes: Uint8Array, at: number): [number, number] | null {
    let value = 0;
    for (let n = 0; n < 10 && at + n < bytes.length; n++) {
        const byte = bytes[at + n];
        if (n < 5) value += (byte & 0x7f) * 2 ** (7 * n);
        if (!(byte & 0x80)) return [value % 2 ** 32, at + n + 1];
    }
    return null;
}

/** The batch fields of a payload: `batch_size` (3), `batch_index` (4) and `batch_id` (5). */
function headerOf(bytes: Uint8Array): Header | null {
    const header = { id: 0, size: 0, index: 0 };
    let at = 0;
    while (at < bytes.length) {
        const tag = varint(bytes, at);
        if (!tag) return null;
        const [field, wire] = [Math.floor(tag[0] / 8), tag[0] % 8];
        at = tag[1];
        if (wire === 0) {
            const value = varint(bytes, at);
            if (!value) return null;
            at = value[1];
            if (field === 3) header.size = value[0];
            else if (field === 4) header.index = value[0];
            else if (field === 5) header.id = value[0];
        } else if (wire === 2) {
            const length = varint(bytes, at);
            if (!length) return null;
            at = length[1] + length[0];
        } else if (wire === 1) at += 8;
        else if (wire === 5) at += 4;
        else return null;
    }
    return header.size > 0 && header.size <= MOST_EXPORT_CODES ? header : null;
}

/**
 * The exports `texts` belong to and which of their codes were read. The first code of an export has `batch_index` 0; an
 * export that has a code whose index equals its size is counted from 1.
 */
export function exportProgress(texts: string[]): ExportProgress[] {
    const byExport = new Map<number, { size: number; indexes: Set<number> }>();
    for (const text of texts) {
        const bytes = payloadOf(text);
        const header = bytes && headerOf(bytes);
        if (!header || header.index > header.size) continue;
        const entry = byExport.get(header.id) ?? { size: header.size, indexes: new Set<number>() };
        entry.indexes.add(header.index);
        byExport.set(header.id, entry);
    }
    return [...byExport.values()].map(({ size, indexes }) => {
        const fromOne = indexes.has(size);
        const have = new Set([...indexes].map((i) => (fromOne ? i : i + 1)).filter((n) => n >= 1 && n <= size));
        const missing = Array.from({ length: size }, (_, i) => i + 1).filter((n) => !have.has(n));
        return { size, have: [...have].sort((a, b) => a - b), missing };
    });
}

/** Whether `texts` hold at least one export, and every export in them is whole. */
export function exportsComplete(texts: string[]): boolean {
    const exports = exportProgress(texts);
    return exports.length > 0 && exports.every((e) => e.missing.length === 0);
}

/**
 * `texts` with the codes of exports first, each export's codes in the order of the export (the exports in the order they
 * were first seen), then the others in the order given: the order in which a person would add them.
 */
export function inExportOrder(texts: string[]): string[] {
    const firstSeen = new Map<number, number>();
    const keyed = texts.map((text, at) => {
        const bytes = payloadOf(text);
        const header = bytes && headerOf(bytes);
        if (!header || header.index > header.size) return { text, key: [1, at, 0] };
        if (!firstSeen.has(header.id)) firstSeen.set(header.id, firstSeen.size);
        return { text, key: [0, firstSeen.get(header.id) as number, header.index] };
    });
    return keyed.sort((a, b) => a.key[0] - b.key[0] || a.key[1] - b.key[1] || a.key[2] - b.key[2]).map((k) => k.text);
}
