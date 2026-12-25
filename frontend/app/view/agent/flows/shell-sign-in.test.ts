// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Terminal } from "@xterm/xterm";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ agentMode: "container" as string | undefined, dispatched: [] as unknown[] }));

vi.mock("@/app/store/global", () => ({ getBlockMetaKeyAtom: () => () => hub.agentMode }));
vi.mock("@/app/store/agent-pane-state-store", () => ({
    snapshot: () => ({}),
    dispatch: (blockId: string, command: unknown) => hub.dispatched.push([blockId, command]),
}));

import { registerShellDrawer, shellScreen, shellSignInCommand, signInInShell, type ShellScreen } from "./shell-sign-in";

const COMMAND = "claude auth login";

/** A terminal showing `lines`, the cursor on the last one. */
const terminal = (...lines: string[]) => ({
    buffer: {
        // As xterm gives a row: a space the program printed stays.
        active: { baseY: 0, cursorY: lines.length - 1, getLine: (y: number) => ({ translateToString: () => lines[y] }) },
    },
});

describe("what the drawer's screen shows", () => {
    it.each([
        ["an empty prompt", ["agent@9f2c:/workspace$ "], "prompt"],
        ["a prompt under earlier output", ["Login successful.", "agent@9f2c:/workspace$ "], "prompt"],
        ["a prompt with the pane's own lines written below it", ["agent@9f2c:/workspace$ ", "[system] a note", ""], "prompt"],
        ["a sign-in waiting for its code", ["agent@9f2c:/workspace$ claude auth login", "Paste code here if prompted > "], "busy"],
        ["a command the person is typing", ["agent@9f2c:/workspace$ echo $"], "busy"],
        ["a program that printed a line and waits", ["agent@9f2c:/workspace$ sleep 60", ""], "busy"],
        ["a Docker error", ["Error response from daemon: container abc is not running"], "busy"],
        ["nothing yet", ["", ""], "blank"],
    ])("%s", (_name, lines, expected) => {
        expect(shellScreen(terminal(...lines))).toBe(expected);
    });

    it("is blank with no terminal", () => {
        expect(shellScreen(undefined)).toBe("blank");
    });

    it("reads bash's prompt in a real terminal: new, after a command, after Ctrl+C, after Enter, after clear", async () => {
        const term = new Terminal({ allowProposedApi: true, cols: 80, rows: 12 });
        const prompt = "\x1b[?2004h\x1b[01;32magent@9f2c\x1b[00m:\x1b[01;34m/workspace\x1b[00m$ ";
        const after = async (data: string) => {
            await new Promise<void>((resolve) => term.write(data, resolve));
            return shellScreen(term);
        };
        expect(await after(prompt)).toBe("prompt");
        expect(await after("ls\r\nnotes.txt\r\n" + prompt)).toBe("prompt");
        expect(await after("\r\n" + prompt)).toBe("prompt");
        expect(await after("claude auth login\r\nPaste code here if prompted > ")).toBe("busy");
        expect(await after("^C\r\n" + prompt)).toBe("prompt");
        expect(await after("\x1b[H\x1b[2J\x1b[3J" + prompt)).toBe("prompt");
        expect(await after("echo half a comm")).toBe("busy");
        term.dispose();
    });
});

describe("whose sign-in is run from the Shell drawer", () => {
    const claude = { containerShellSignIn: COMMAND } as never;

    it("is a container agent's, for a harness that says so", () => {
        expect(shellSignInCommand("b", claude, false)).toBe(COMMAND);
        expect(shellSignInCommand("b", {} as never, false)).toBeUndefined();
        expect(shellSignInCommand("b", undefined, false)).toBeUndefined();
    });

    it("is not one with no account yet: there is no container to sign in", () => {
        expect(shellSignInCommand("b", claude, true)).toBeUndefined();
    });

    it("is never a host agent's", () => {
        hub.agentMode = "host";
        expect(shellSignInCommand("b", claude, false)).toBeUndefined();
    });
});

describe("signing in from the Shell drawer", () => {
    let screen: ShellScreen;
    let typed: string[];
    let notices: string[];
    let unregister: () => void;
    const notify = (n: string) => notices.push(n);
    const drawer = () => ({
        screen: () => screen,
        type: (text: string) => {
            typed.push(text);
            screen = "busy";
            return true;
        },
    });

    beforeEach(() => {
        vi.useFakeTimers();
        hub.agentMode = "container";
        hub.dispatched.length = 0;
        screen = "prompt";
        typed = [];
        notices = [];
        unregister = registerShellDrawer("b", drawer());
    });
    afterEach(() => {
        unregister();
        vi.useRealTimers();
    });

    const run = async (...presses: Promise<void>[]) => {
        await vi.advanceTimersByTimeAsync(20_000);
        await Promise.all(presses);
    };

    it("opens the drawer, types the command once, and says where to finish", async () => {
        await run(signInInShell("b", COMMAND, notify));
        expect(hub.dispatched).toEqual([["b", { type: "DetailsExpand" }]]);
        expect(typed).toEqual([`${COMMAND}\r`]);
        expect(notices.at(-1)).toContain("Finish the sign-in in the Shell drawer");
        expect(notices.at(-1)).toContain("every container agent on this account on this computer");
    });

    it("types it once for two presses, and nothing into a sign-in already running", async () => {
        await run(signInInShell("b", COMMAND, notify), signInInShell("b", COMMAND, notify));
        expect(typed).toHaveLength(1);
        await run(signInInShell("b", COMMAND, notify));
        expect(typed).toHaveLength(1);
        expect(notices.at(-1)).toContain(`run ${COMMAND} there`);
    });

    it("waits for a new drawer's shell to print its prompt", async () => {
        unregister();
        screen = "blank";
        const press = signInInShell("b", COMMAND, notify);
        await vi.advanceTimersByTimeAsync(1_000);
        unregister = registerShellDrawer("b", drawer());
        await vi.advanceTimersByTimeAsync(5_000);
        expect(typed).toEqual([]);
        screen = "prompt";
        await run(press);
        expect(typed).toEqual([`${COMMAND}\r`]);
    });

    it("types nothing and says what to do when no prompt comes", async () => {
        screen = "blank";
        await run(signInInShell("b", COMMAND, notify));
        expect(typed).toEqual([]);
        expect(notices.at(-1)).toContain("Nothing was typed");
        expect(notices.at(-1)).toContain("isn't running");
    });
});
