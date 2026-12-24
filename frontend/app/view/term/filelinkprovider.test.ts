// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { ILink, Terminal } from "@xterm/xterm";
import { afterEach, describe, expect, it, vi } from "vitest";

import { FilePathLinkProvider, registerFilePathLinks, webUrlRanges } from "./filelinkprovider";

/** A terminal of `cols` columns showing `text` the way xterm soft-wraps it: full rows, each after the first marked wrapped. */
function wrapped(text: string, cols: number): Terminal {
    const rows: string[] = [];
    for (let i = 0; i < text.length; i += cols) rows.push(text.slice(i, i + cols));
    const lines = rows.map((row, i) => ({ isWrapped: i > 0, translateToString: (trim?: boolean) => (trim ? row.trimEnd() : row) }));
    return { buffer: { active: { getLine: (y: number) => lines[y] } } } as unknown as Terminal;
}

function linksOnRow(term: Terminal, row: number): ILink[] {
    let found: ILink[] = [];
    new FilePathLinkProvider(term, () => {}).provideLinks(row, (links) => {
        found = links ?? [];
    });
    return found;
}

const URL = "https://portal.nousresearch.com/manage-subscription?user_code=ABCD-1234";

describe("the file path links never cover a web address", () => {
    it("finds a web address and where it ends, without the full stop after it", () => {
        const text = `1. Open: ${URL}. Then wait`;
        const [one] = webUrlRanges(text);
        expect(text.slice(one.start, one.end)).toBe(URL);
    });

    it("has no file link on any row of a web address wrapped over four rows", () => {
        const term = wrapped(`1. Open: ${URL}`, 20);
        for (let row = 1; row <= 4; row++) expect(linksOnRow(term, row), `row ${row}`).toEqual([]);
    });

    it("has no file link on a web address that fits one row", () => {
        expect(linksOnRow(wrapped(`1. Open: ${URL}`, 200), 1)).toEqual([]);
    });

    it("still links a file path beside the address, and one on a row of its own", () => {
        const term = wrapped(`see /usr/local/bin/node and ${URL}`, 200);
        const links = linksOnRow(term, 1);
        expect(links.map((l) => l.text)).toEqual(["/usr/local/bin/node"]);
        expect(linksOnRow(wrapped("edit /srv/app/main.ts now", 200), 1).map((l) => l.text)).toEqual(["/srv/app/main.ts"]);
    });

    it("links a path that starts the row after an address ended by a space at the right edge", () => {
        const term = wrapped("https://example.com /tmp/file.ts", 20);
        expect(linksOnRow(term, 2).map((l) => l.text)).toEqual(["/tmp/file.ts"]);
    });

    it("keeps a path that wraps no web address alone, whatever the width", () => {
        const term = wrapped("open /home/user/project/file.ts", 40);
        expect(linksOnRow(term, 1).map((l) => l.text)).toEqual(["/home/user/project/file.ts"]);
    });
});

describe("file paths as links", () => {
    afterEach(() => delete (globalThis as unknown as { window?: unknown }).window);

    const registered = (nativeDialogs: boolean) => {
        (globalThis as unknown as { window: unknown }).window = { api: { getHostCaps: () => ({ nativeDialogs }) } };
        const registerLinkProvider = vi.fn();
        registerFilePathLinks({ registerLinkProvider } as unknown as Terminal, () => "/work");
        return registerLinkProvider.mock.calls.length;
    };

    it("are offered where the host can open them", () => {
        expect(registered(true)).toBe(1);
    });

    it("are not offered in AgentMux Web, where a click would do nothing", () => {
        expect(registered(false)).toBe(0);
    });
});
