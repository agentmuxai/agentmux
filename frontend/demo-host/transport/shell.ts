// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The demo's terminal: a pretend shell that runs inside the page. It echoes what is typed, keeps a short history and
 * answers a few commands from invented text. Nothing is executed and nothing leaves the page.
 */

import { seedEditorFile } from "./seed";

export type ShellState = { out: string; line: string; history: string[]; at: number };

const PROMPT = "\x1b[32mdemo@acme-web\x1b[0m:\x1b[34m~\x1b[0m$ ";
const GREETING = "Demo shell. Nothing runs on your computer. Type \x1b[33mhelp\x1b[0m for the commands.\n";

const HEADER = seedEditorFile();

const FILES: Record<string, string> = {
    "README.md": "# acme-web\n\nA small demo shop. `GET /cart/total` returns the cart total with tax.\n",
    "src/api/products.ts": "export const TAX = 0.0825;\n\nexport function getProducts() {\n  return [{ id: 1, name: 'Mug', price: 14 }];\n}\n",
    "tests/cart.test.ts": "test('the header shows the cart total', () => {\n  expect(total([{ price: 14 }, { price: 28 }])).toBe(45.47);\n});\n",
    "src/components/Header.tsx": HEADER.content,
};

const HELP = [
    "help              this list",
    "ls [folder]       list files",
    "cat <file>        show a file",
    "git status|log|diff",
    "npm test          run the tests",
    "pwd, whoami, date, echo, clear",
    "",
].join("\n");

const GIT: Record<string, string> = {
    status: "On branch cart-total\nChanges not staged for commit:\n  \x1b[31mmodified:   src/components/Header.tsx\x1b[0m\n",
    log: "\x1b[33m3f9c1a2\x1b[0m Add the cart total endpoint\n\x1b[33mb7d40e5\x1b[0m Show items in the header\n\x1b[33m1c2a9f0\x1b[0m Start acme-web\n",
    diff: "\x1b[1msrc/components/Header.tsx\x1b[0m\n\x1b[31m-export function Header() {\x1b[0m\n\x1b[32m+export function Header(props: { items: number; total: number }) {\x1b[0m\n",
};

function list(folder: string): string {
    const prefix = folder.replace(/^\.\/?/, "").replace(/\/?$/, "/").replace(/^\/$/, "");
    const names = new Set<string>();
    for (const path of Object.keys(FILES)) {
        if (!path.startsWith(prefix)) continue;
        const [first, ...rest] = path.slice(prefix.length).split("/");
        names.add(rest.length ? `\x1b[34m${first}/\x1b[0m` : first);
    }
    return names.size ? `${[...names].sort().join("  ")}\n` : `ls: ${folder}: no such folder\n`;
}

/** What one command prints; `saved` holds the editor's unsaved-to-disk copies, so `cat` shows an edit made there. */
export function runCommand(line: string, saved: Record<string, string> = {}): string {
    const [name, ...args] = line.trim().split(/\s+/);
    if (!name) return "";
    if (name === "help") return HELP;
    if (name === "pwd") return "/acme-web\n";
    if (name === "whoami") return "demo\n";
    if (name === "date") return `${new Date().toDateString()}\n`;
    if (name === "echo") return `${args.join(" ")}\n`;
    if (name === "ls") return list(args[0] ?? "");
    if (name === "cat") {
        const path = String(args[0] ?? "").replace(/^\.\//, "");
        const text = saved[`/acme-web/${path}`] ?? FILES[path];
        return text === undefined ? `cat: ${args[0] ?? ""}: no such file\n` : text.replace(/\n?$/, "\n");
    }
    if (name === "git") return GIT[args[0]] ?? "demo git knows status, log and diff\n";
    if (name === "npm" && (args[0] === "test" || args[1] === "test")) {
        return "\n> acme-web@1.0.0 test\n\n \x1b[32m✓\x1b[0m tests/cart.test.ts (1)\n\n Test Files  \x1b[32m1 passed\x1b[0m (1)\n      Tests  \x1b[32m1 passed\x1b[0m (1)\n";
    }
    return `demo shell: ${name}: not part of this demo. Type help.\n`;
}

const crlf = (text: string) => text.replace(/\r?\n/g, "\r\n");

/** The shell's fixed text. */
export const shellText = () => [GREETING, FILES, HELP];

export function newShell(): ShellState {
    return { out: crlf(GREETING) + PROMPT, line: "", history: [], at: 0 };
}

/** Takes what was typed or pasted and returns what the terminal should print for it. */
export function typeInto(shell: ShellState, input: string, saved: Record<string, string> = {}): string {
    let printed = "";
    const replace = (next: string) => {
        printed += "\b \b".repeat([...shell.line].length) + next;
        shell.line = next;
    };
    // Arrow keys and other escape sequences arrive whole; keep each as one key.
    for (const key of input.match(/\x1b(\[|O)[0-9;]*[A-Za-z~]|[\s\S]/gu) ?? []) {
        if (key === "\r" || key === "\n") {
            const line = shell.line;
            shell.line = "";
            if (line.trim()) shell.history.push(line);
            shell.at = shell.history.length;
            printed += "\r\n" + (line.trim() === "clear" ? "\x1b[2J\x1b[H" : crlf(runCommand(line, saved))) + PROMPT;
        } else if (key === "\x7f" || key === "\b") {
            if (!shell.line) continue;
            shell.line = [...shell.line].slice(0, -1).join("");
            printed += "\b \b";
        } else if (key === "\x03") {
            shell.line = "";
            printed += "^C\r\n" + PROMPT;
        } else if (key === "\x0c") {
            printed += "\x1b[2J\x1b[H" + PROMPT + shell.line;
        } else if (key === "\x1b[A" || key === "\x1b[B") {
            shell.at = Math.max(0, Math.min(shell.history.length, shell.at + (key === "\x1b[A" ? -1 : 1)));
            replace(shell.history[shell.at] ?? "");
        } else if (key >= " ") {
            shell.line += key;
            printed += key;
        }
    }
    shell.out += printed;
    return printed;
}

/** Whether a block runs a shell: a terminal pane, or a shell drawn inside another pane (an agent's drawer). */
export function runsShell(meta: Record<string, unknown> | undefined): boolean {
    return meta?.view === "term" || meta?.controller === "shell";
}

/** The shell of `blockId`, started on first use: the event that draws its whole screen, wherever it is shown. */
export function attachShell(shells: Record<string, ShellState>, blockId: string): Record<string, unknown> {
    const shell = (shells[blockId] ??= newShell());
    // A screen reset and then the whole session, so a shell that is shown again reads as it did.
    return terminalEvent(blockId, `\x1bc${shell.out}`);
}

/** The event that puts `text` on a terminal pane's screen. */
export function terminalEvent(blockId: string, text: string): Record<string, unknown> {
    let binary = "";
    for (const byte of new TextEncoder().encode(text)) binary += String.fromCharCode(byte);
    return {
        event: "blockfile",
        scopes: [`block:${blockId}`],
        data: { zoneid: blockId, filename: "term", fileop: "append", data64: btoa(binary) },
    };
}
