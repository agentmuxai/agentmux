// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { ILink, ILinkProvider, Terminal } from "@xterm/xterm";
import { hostHas } from "@/util/host-caps";

// Patterns ordered by specificity — earlier matches take priority
const FILE_PATH_REGEXES: RegExp[] = [
    // Windows absolute: C:\Users\foo\bar.ts, C:/Users/foo/bar.ts (comment-hygiene: allow)
    /[A-Za-z]:[\\\/][\w.\-\\\/]+[\w.\-]/g,

    // Unix absolute: /home/user/file.ts, /usr/bin/node
    /\/[\w.\-]+(?:\/[\w.\-]+)+/g,

    // Relative with extension: ./src/app.ts, ../config/settings.json, src/components/App.tsx (comment-hygiene: allow)
    /\.{0,2}\/[\w.\-]+(?:\/[\w.\-]+)*\.[\w]+/g,

    // Home dir: ~/Documents/file.txt, ~/.config/settings.json
    /~\/[\w.\-]+(?:\/[\w.\-]+)*/g,
];

// Match trailing :line or :line:col suffix
const LINE_COL_SUFFIX = /^(.+):(\d+)(?::(\d+))?$/;

// A web address, the same shape the web-links addon finds. A path-like piece of one ("//host.name/page") is part of
// the address, never a file: a file link over it would take the click from the web link.
const WEB_URL = /(?:https?|HTTPS?):[/]{2}[^\s"'!*(){}|\\\^<>`]*[^\s"':,.!?{}|\\\^~[\]`()<>]/g;

/** Where each web address starts and ends in `text`. */
export function webUrlRanges(text: string): Array<{ start: number; end: number }> {
    const ranges: Array<{ start: number; end: number }> = [];
    for (const m of text.matchAll(WEB_URL)) ranges.push({ start: m.index, end: m.index + m[0].length });
    return ranges;
}

// The most a wrapped line is read for web addresses, either way from the row.
const MAX_LOGICAL_LINE = 2048;

export class FilePathLinkProvider implements ILinkProvider {
    constructor(
        private readonly terminal: Terminal,
        private readonly handler: (path: string) => void
    ) {}

    provideLinks(lineNumber: number, callback: (links: ILink[] | undefined) => void): void {
        const line = this.getLineText(lineNumber);
        if (!line) {
            callback(undefined);
            return;
        }

        // A web address wraps over several rows in a narrow pane, so the row is read with the rows it wraps into.
        const { text, offset } = this.getLogicalLine(lineNumber);
        const urls = webUrlRanges(text);
        const links: ILink[] = [];
        for (const match of this.findPaths(line)) {
            if (urls.some((u) => match.start + offset < u.end && match.end + offset > u.start)) continue;
            links.push({
                range: {
                    start: { x: match.start + 1, y: lineNumber },
                    end: { x: match.end, y: lineNumber },
                },
                text: match.text,
                decorations: { pointerCursor: true, underline: true },
                activate: (_event, text) => {
                    this.handler(text);
                },
            });
        }
        callback(links.length > 0 ? links : undefined);
    }

    private getLineText(lineNumber: number): string | undefined {
        const buffer = this.terminal.buffer.active;
        const line = buffer.getLine(lineNumber - 1);
        return line?.translateToString(true);
    }

    /** The row with the rows it wraps from and into, and where the row starts in that text. Rows keep their trailing
     *  spaces: a space at the right edge is what separates an address from a path that starts the next row. */
    private getLogicalLine(lineNumber: number): { text: string; offset: number } {
        const buffer = this.terminal.buffer.active;
        let top = lineNumber - 1;
        const above: string[] = [];
        let length = 0;
        while (buffer.getLine(top)?.isWrapped && length < MAX_LOGICAL_LINE) {
            const row = buffer.getLine(--top)?.translateToString(false);
            if (row === undefined) break;
            above.unshift(row);
            length += row.length;
        }
        const below: string[] = [];
        length = 0;
        let bottom = lineNumber;
        while (buffer.getLine(bottom)?.isWrapped && length < MAX_LOGICAL_LINE) {
            const row = buffer.getLine(bottom++)?.translateToString(false);
            if (row === undefined) break;
            below.push(row);
            length += row.length;
        }
        const before = above.join("");
        const own = buffer.getLine(lineNumber - 1)?.translateToString(false) ?? "";
        return { text: before + own + below.join(""), offset: before.length };
    }

    private findPaths(text: string): Array<{ start: number; end: number; text: string }> {
        const results: Array<{ start: number; end: number; text: string }> = [];

        for (const regex of FILE_PATH_REGEXES) {
            regex.lastIndex = 0;
            let match: RegExpExecArray | null;
            while ((match = regex.exec(text)) !== null) {
                const start = match.index;
                const end = start + match[0].length;
                // Skip if this region overlaps with an earlier match
                if (!results.some((r) => start >= r.start && start < r.end)) {
                    // Also try to consume a trailing :line or :line:col suffix
                    const remaining = text.slice(end);
                    const suffixMatch = remaining.match(/^:(\d+)(?::(\d+))?/);
                    const fullEnd = suffixMatch ? end + suffixMatch[0].length : end;
                    const fullText = text.slice(start, fullEnd);
                    results.push({ start, end: fullEnd, text: fullText });
                }
            }
        }
        return results;
    }
}

/** Make `terminal`'s file paths links, on a host that can open them: in AgentMux Web a click would do nothing. */
export function registerFilePathLinks(terminal: Terminal, getCwd: () => string | undefined): void {
    if (!hostHas("nativeDialogs")) return;
    terminal.registerLinkProvider(new FilePathLinkProvider(terminal, makeFilePathHandler(getCwd)));
}

/**
 * Resolve a raw file path from terminal output and open it.
 * - Paths with :line suffix open in VS Code at that line.
 * - Absolute paths open in the native file explorer.
 * - Relative paths are resolved against the terminal CWD.
 */
export function makeFilePathHandler(getCwd: () => string | undefined): (rawPath: string) => void {
    return (rawPath: string) => {
        const lineMatch = rawPath.match(LINE_COL_SUFFIX);
        const path = lineMatch ? lineMatch[1] : rawPath;
        const line = lineMatch ? lineMatch[2] : undefined;

        let resolved = path;
        if (!isAbsolute(path)) {
            const cwd = getCwd();
            if (cwd) {
                resolved = cwd + "/" + path;
            }
        }

        // Normalize backslashes to forward slashes
        resolved = resolved.replace(/\\/g, "/");

        const api = window.api;
        if (!api) return;

        if (line) {
            // Open in VS Code at specific line
            api.openExternal(`vscode://file/${encodeURI(resolved)}:${line}`);
        } else {
            // Reveal in file explorer (Explorer/Finder/file manager)
            void Promise.resolve(api.revealInFileExplorer(resolved)).catch(console.error);
        }
    };
}

function isAbsolute(path: string): boolean {
    // Unix absolute
    if (path.startsWith("/")) return true;
    // Windows absolute (C:\ or C:/)
    if (/^[A-Za-z]:[\\\/]/.test(path)) return true;
    // Home dir expansion
    if (path.startsWith("~/")) return true;
    return false;
}
