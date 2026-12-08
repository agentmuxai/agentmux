// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a search result shows: the words the person typed, found again in the message and marked, with a little of the text
// around the first of them.

/** The words of a search as the store reads them: split on blank space, those with a letter or a digit. */
export function searchWords(query: string): string[] {
    return query
        .split(/\s+/)
        .filter((w) => /[\p{L}\p{N}]/u.test(w))
        .slice(0, 8);
}

export interface SnippetPart {
    text: string;
    /** This part is one of the words searched for. */
    hit: boolean;
}

const CONTEXT_BEFORE = 30;
const SNIPPET_LENGTH = 160;

function escapeRegExp(text: string): string {
    return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** The text of a message cut to about SNIPPET_LENGTH characters around its first match, in parts that say which are matches. */
export function snippetOf(body: string, query: string): SnippetPart[] {
    const flat = body.replace(/\s+/g, " ").trim();
    const words = searchWords(query);
    if (words.length === 0) return flat ? [{ text: flat.slice(0, SNIPPET_LENGTH), hit: false }] : [];
    const pattern = new RegExp(words.map(escapeRegExp).join("|"), "giu");
    const first = pattern.exec(flat);
    const from = first ? Math.max(0, first.index - CONTEXT_BEFORE) : 0;
    const cut = flat.slice(from, from + SNIPPET_LENGTH);
    // exec moved the expression along; matchAll starts from where it stands.
    pattern.lastIndex = 0;
    const parts: SnippetPart[] = [];
    if (from > 0) parts.push({ text: "…", hit: false });
    let last = 0;
    for (const m of cut.matchAll(pattern)) {
        if (m.index > last) parts.push({ text: cut.slice(last, m.index), hit: false });
        parts.push({ text: m[0], hit: true });
        last = m.index + m[0].length;
    }
    if (last < cut.length) parts.push({ text: cut.slice(last), hit: false });
    if (from + SNIPPET_LENGTH < flat.length) parts.push({ text: "…", hit: false });
    return parts;
}

/** Whether `body` holds every word of the query, the last as the start of a word (what the store finds): for the fake store and the tests. */
export function matchesQuery(body: string, query: string): boolean {
    const words = searchWords(query).map((w) => w.toLowerCase());
    if (words.length === 0) return false;
    const tokens = body.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
    return words.every((w, i) => {
        const wanted = w.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
        if (wanted.length === 0) return true;
        return wanted.every((piece, j) => tokens.some((t) => (i === words.length - 1 && j === wanted.length - 1 ? t.startsWith(piece) : t === piece)));
    });
}
